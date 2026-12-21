//! Editor-independent simulation systems.
mod animation;
mod animation_machine;
mod audio;
mod behavior;
mod behavior_lod;
mod camera;
mod character;
mod cinematic;
mod clock;
mod collision;
mod crash_report;
mod dynamic_resolution;
mod dynamics;
mod environment;
mod fragments;
mod graph;
mod graph_io;
mod hierarchical_lod;
mod ik;
mod input;
mod interpolation;
mod jobs;
mod localization;
mod memory;
mod mesh_collision;
mod mesh_lod;
mod morph;
mod navigation;
mod network_debug;
#[cfg(test)]
mod network_integration;
mod network_session;
mod particles;
mod perception;
mod prediction;
mod quality;
mod replication;
mod retarget;
mod root_motion;
mod save_game;
mod scene_audio;
mod session;
mod simulation_lod;
mod skinning;
mod terrain_collision;
mod timeline;
mod transport;
mod ui;
mod ui_io;
mod virtual_texture;
mod waypoints;
mod world_loader;
mod world_runtime;
mod world_store;
mod world_stream;

pub use animation::{blend_poses, AnimationPlayer, PlaybackMode};
pub use animation_machine::{AnimationMachine, AnimationState, Condition, Transition};
pub use audio::{
    AudioBus, AudioMixer, AudioZone, Listener, SpatialSource, VoiceHandle, VoiceSettings,
};
pub use behavior::{BehaviorContext, BehaviorNode, BehaviorStatus, BehaviorTree};
pub use behavior_lod::{BehaviorLod, EntityBehaviorContext};
pub use camera::{CameraMode, CameraPose, CameraRig};
pub use character::{Character, CharacterConfig};
pub use cinematic::{CameraInterpolation, CameraKey, CameraSequence, CinematicPose};
pub use clock::{FixedClock, StepPlan};
pub use collision::{BoxCastHit, BoxCollider, ColliderHit, CollisionWorld, TriggerEvent};
pub use crash_report::write_crash_report;
pub use dynamic_resolution::{DynamicResolution, ResolutionSettings};
pub use dynamics::{BoxDynamics, DistanceJoint, DynamicBox};
pub use environment::{
    sky_radiance, sun_direction, HeightFog, Weather, WeatherKey, WeatherTimeline,
};
pub use fragments::{FragmentAssembler, Fragmenter};
pub use graph::{
    DataLink, ExecLink, ExecPort, Graph, GraphEvent, GraphNode, GraphState, NodeKind, Program,
    Value, ValueType, GRAPH_VARIABLES, MAX_GRAPH_NODES,
};
pub use hierarchical_lod::{HlodGroup, HlodProxy, HlodSelection, HlodTree};
pub use ik::{solve_two_bone, IkResult};
pub use input::{Action, InputFrame, InputMap};
pub use interpolation::{PoseInterpolator, RemotePose};
pub use jobs::{CancelToken, Job, JobError, JobPool};
pub use localization::{format_message, LocalizationCatalog, PluralForm, PluralRule};
pub use memory::{MemoryKind, MemoryReservation, MemorySnapshot, MemoryTracker, MemoryUsage};
pub use mesh_collision::MeshCollision;
pub use mesh_lod::MeshLodSelector;
pub use morph::morph_vertices;
pub use navigation::{
    CrowdStep, NavAgent, NavAgentState, NavBuildSettings, NavCrowd, NavMesh, NavObstacle,
    NavObstacles, NavPath, NavPoint,
};
pub use network_debug::NetworkStats;
pub use network_session::{ConnectionKey, PlayerId, SessionEvent, SessionHost, SessionSettings};
pub use particles::{EmitterSettings, ParticleEmitter, ParticleInstance, ParticleStep};
pub use perception::{hear, Noise, SeenTarget, SenseTarget, SightSensor, SightSettings};
pub use prediction::PredictionBuffer;
pub use quality::{QualitySettings, QualityTier};
pub use replication::{
    ComponentChange, ComponentId, EntityId, ReplicaStore, ReplicationDelta, ReplicationSender,
    ReplicationWorld,
};
pub use retarget::Retargeter;
pub use root_motion::{root_motion, RootMotion};
pub use save_game::{migrate_save, SaveStore};
pub use scene_audio::SceneAudio;
pub use session::PlaySession;
pub use simulation_lod::{SimulationLod, SimulationLodConfig, SimulationStep, SimulationTier};
pub use skinning::{skin_vertices, SkinnedVertices};
pub use terrain_collision::TerrainCollision;
pub use timeline::{CinematicTimeline, TimelineEvent, TimelinePlayer};
pub use transport::{DatagramPeer, DatagramSocket, Delivery};
pub use ui::{UiContent, UiDraw, UiEvent, UiInput, UiLayout, UiLength, UiNode, UiRect, UiTree};
pub use ui_io::UiDocument;
pub use virtual_texture::{PageInstall, TexturePage, VirtualTextureCache, VirtualTextureInfo};
pub use waypoints::{RouteGoal, RouteMode, Waypoint, WaypointRoute};
pub use world_loader::{LoadOutcome, LoadResult, WorldLoader};
pub use world_runtime::{StreamedWorld, WorldDiagnostics, WorldUpdate};
pub use world_store::{WorldBundle, WorldCellStore};
pub use world_stream::{StreamAction, StreamConfig, StreamPlan, StreamRequest, WorldStreamer};
