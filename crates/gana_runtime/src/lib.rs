//! Editor-independent simulation systems.
mod animated_character;
mod animation;
mod animation_lod;
mod animation_machine;
mod audio;
mod audio_stream;
mod behavior;
mod behavior_debug;
mod behavior_document;
mod behavior_graph;
mod behavior_io;
mod behavior_lod;
mod behavior_machine;
mod behavior_machine_document;
mod camera;
mod character;
mod character_take_player;
mod cinematic;
mod clock;
mod collision;
mod crash_report;
mod diagnostics;
mod dynamic_resolution;
mod dynamics;
mod environment;
mod facial;
mod foot_lock;
mod foot_plant;
mod fragments;
mod gl_anisotropy;
mod gl_camera_clusters;
mod gl_clustered_lights;
mod gl_directional_shadow;
mod gl_frame_timer;
mod gl_hdr_target;
mod gl_instance_device;
mod gl_instanced_draw;
mod gl_material_program;
mod gl_mesh_device;
mod gl_reflection_probe;
mod gl_scene_renderer;
mod gl_scene_state;
mod gl_scene_virtual_textures;
mod gl_sky;
mod gl_surface_mip_stream;
mod gl_texture_device;
mod gl_tone_mapper;
mod gl_transfer;
mod gl_vegetation_renderer;
mod gl_water_capture;
mod graph;
mod graph_io;
mod headless;
mod hierarchical_lod;
mod hlod_bake;
mod ik;
mod input;
mod instance_device;
mod instance_presentation;
mod instance_upload;
mod interpolation;
mod jobs;
mod light_clusters;
mod local_light_selection;
mod localization;
mod material_local_lights;
mod material_shader;
mod memory;
mod mesh_collision;
mod mesh_draw_data;
mod mesh_lod;
mod morph;
mod multiplayer_client;
mod multiplayer_server;
mod multiplayer_world;
mod navigation;
mod navigation_behavior_host;
mod network_debug;
mod network_input;
#[cfg(test)]
mod network_integration;
mod network_session;
mod particles;
mod perception;
mod perception_behavior;
mod player_authority;
mod prediction;
mod quality;
mod reference_world;
mod reflection_clouds;
mod remote_players;
mod render_batches;
mod render_camera;
mod render_order;
mod render_surface;
mod replication;
mod retarget;
mod retarget_map;
mod rigid_box;
mod rigid_surface;
mod root_motion;
mod route_navigation;
mod runtime_visibility;
mod save_game;
mod scene_audio;
mod scene_behavior;
mod scene_behavior_bundle;
mod scene_behavior_document;
mod scene_behavior_graph_document;
mod scene_behavior_mailbox;
mod scene_behavior_runtime;
mod scene_mesh_cache;
mod scene_occlusion;
mod scene_particles;
mod scene_rigid_boxes;
mod scene_simulation;
mod scene_terrain;
mod scene_vegetation;
mod server_peers;
mod session;
mod simulation_lod;
mod skinning;
mod snapshot_channel;
mod spatial_origin;
mod surface_mip_stream;
mod surface_textures;
mod terrain_collision;
mod terrain_residency;
mod texture_mip_stream;
mod texture_prefetch;
mod texture_projection;
mod timed_behavior_actions;
mod timeline;
mod tone_mapping;
mod transport;
mod ui;
mod ui_io;
mod vegetation_render;
mod vegetation_stream;
mod vehicle;
mod view_frustum;
mod virtual_texture;
mod virtual_texture_projection;
mod waypoints;
mod world_audit;
mod world_change_audit;
mod world_change_layers;
mod world_changes;
mod world_hlod;
mod world_hlod_cross;
mod world_layer_history;
mod world_layer_validation;
mod world_loader;
mod world_mesh_cache;
mod world_patch_validation;
mod world_residency;
mod world_runtime;
mod world_store;
mod world_stream;
mod world_stream_metrics;
mod world_terrain_cache;
mod world_traversal;
pub use reference_world::{
    alpine_showcase, reference_world, reference_world_route, ReferenceWorldSpec,
};

pub use animated_character::{
    AnimatedCharacter, AnimatedCharacterFrame, CharacterFootPlantConfig, PlantedCharacterFrame,
};
pub use animation::{blend_poses, AnimationPlayer, PlaybackMode};
pub use animation_lod::{AnimationPoseLod, PoseLodSettings};
pub use animation_machine::{AnimationMachine, AnimationState, Condition, Transition};
pub use audio::{
    AudioBus, AudioMixer, AudioZone, Listener, ListenerMotion, SpatialSource, VoiceHandle,
    VoiceSettings,
};
pub use audio_stream::{AudioStream, AudioStreamStatus};
pub use behavior::{
    BehaviorCheckpoint, BehaviorContext, BehaviorNode, BehaviorNodeDebug, BehaviorNodeInfo,
    BehaviorStatus, BehaviorTree,
};
pub use behavior_debug::{BehaviorChange, BehaviorHistory};
pub use behavior_document::BehaviorDocument;
pub use behavior_graph::{GraphBehaviorBindings, GraphBehaviorContext, GraphComparison};
pub use behavior_lod::{BehaviorLod, BehaviorMachineLod, EntityBehaviorContext};
pub use behavior_machine::{
    BehaviorMachine, BehaviorMachineCheckpoint, BehaviorMachineState, BehaviorMachineStep,
    BehaviorTransition,
};
pub use behavior_machine_document::{BehaviorMachineDocument, MachineDocumentState};
pub use camera::{CameraFollowSmoothing, CameraMode, CameraPose, CameraRig};
pub use character::{Character, CharacterConfig};
pub use character_take_player::{
    CharacterDeformInput, CharacterTakeLod, CharacterTakePlayer, DeformedCharacterFrame,
};
pub use cinematic::{CameraInterpolation, CameraKey, CameraSequence, CinematicPose};
pub use clock::{FixedClock, StepPlan};
pub use collision::{
    BoxCastHit, BoxCollider, BoxOverlap, ColliderHit, CollisionWorld, SphereCastHit, SphereOverlap,
    TriggerEvent, TriggerSweepHit,
};
pub use crash_report::{install_crash_report_hook, write_crash_report};
pub use diagnostics::{Diagnostic, DiagnosticLog, Severity};
pub use dynamic_resolution::{DynamicResolution, ResolutionSettings};
pub use dynamics::{
    BoxDynamics, Buoyancy, DistanceJoint, DistanceJointDiagnostic, DistanceLimitDiagnostic,
    DistanceLimitJoint, DynamicBox, DynamicBoxHit,
};
pub use environment::{
    sky_radiance, sun_direction, HeightFog, Weather, WeatherKey, WeatherTimeline,
};
pub use facial::FacialAnimator;
pub use foot_lock::{
    FootContact, FootLock, FootLockFrame, FootLockRig, FootLockSettings, LockedFoot,
};
pub use foot_plant::{
    animated_sole_world, BipedFootPlants, FootPlantController, FootPlantDetector, FootPlantFrame,
    FootPlantSettings, FootPlantStatus, TerrainPlantFrame, TerrainPosePlantFrame,
};
pub use fragments::{FragmentAssembler, Fragmenter};
pub use gl_anisotropy::GlAnisotropy;
pub use gl_camera_clusters::{GlCameraClusterAction, GlCameraClusterConfig, GlCameraClusterStats};
pub use gl_clustered_lights::{GlClusterApi, GlClusteredLights};
pub use gl_directional_shadow::{
    DirectionalShadow, DirectionalShadowCascades, GlDirectionalShadow, GlShadowApi,
    DIRECTIONAL_SHADOW_SPLITS, SHADOW_TEXTURE_UNIT,
};
pub use gl_frame_timer::{GlFrameTimer, GlFrameTimerApi};
pub use gl_hdr_target::{GlHdrTarget, GlHdrTargetApi};
pub use gl_instance_device::{GlInstanceApi, GlInstanceDevice};
pub use gl_instanced_draw::{GlDrawApi, GlDrawStats, GlInstancedDraw};
pub use gl_material_program::{GlMaterialApi, GlMaterialProgram, MaterialFrame};
pub use gl_mesh_device::GlMeshDevice;
pub use gl_reflection_probe::{
    GlProbeFilterApi, GlReflectionProbe, GlReflectionScene, ReflectionProbeSettings,
};
pub use gl_scene_renderer::{
    GlCulledSceneFrame, GlHlodWorldView, GlOrderedWorldView, GlProjectedSurfaceBindings,
    GlSceneFrame, GlSceneMemory, GlSceneMeshRetention, GlScenePass, GlSceneRenderer, GlSceneView,
    GlStreamedSurfaceBindings, GlVirtualSurfaceBindings, GlVirtualWorldView, GlWorldMipLimits,
    GlWorldMipRetention, GlWorldMipSourceResolver, GlWorldMipStreaming, GlWorldView,
    GlWorldVirtualBindings,
};
pub use gl_scene_state::{GlSceneState, GlSceneStateApi};
pub use gl_scene_virtual_textures::{
    GlSceneVirtualTextures, GlVirtualTextureConfig, GlVirtualTextureFrame, GlVirtualTextureInstall,
    GlVirtualTextureMemory, PreparedGlVirtualTextures,
};
pub use gl_sky::{GlSkyProgram, SKY_FRAGMENT, SKY_VERTEX};
pub use gl_surface_mip_stream::{GlMipUploadStats, GlSurfaceMipStream};
pub use gl_texture_device::{
    GlMipTextureDevice, GlTexSubImage2D, GlTextureApi, GlTextureDevice, GlTextureMemory,
    GlTexturePins, GlVirtualAtlas, GlVirtualPageDevice,
};
pub use gl_tone_mapper::{GlToneMapApi, GlToneMapper};
pub use gl_transfer::{GlTransferCapture, GlTransferKind, GlTransferStats};
pub use gl_vegetation_renderer::{GlVegetationFrame, GlVegetationMemory, GlVegetationRenderer};
pub use gl_water_capture::{GlCopyTextureSubImage, GlGetInteger, WaterReflectionSettings};
pub use graph::{
    DataLink, ExecLink, ExecPort, Graph, GraphAnalysis, GraphDebugChange, GraphDebugProbe,
    GraphDebugSession, GraphDebugStep, GraphDebugStop, GraphDebugValue, GraphEvent, GraphNode,
    GraphState, NodeKind, Program, Value, ValueType, GRAPH_VARIABLES, MAX_GRAPH_NODES,
};
pub use headless::{
    run_headless, run_rigid_headless, HeadlessReport, RigidEnergyPeak, RigidHeadlessOptions,
    RigidHeadlessReport, RigidLimitPeak, RigidWorkPeak, MAX_HEADLESS_TICKS,
};
pub use hierarchical_lod::{apply_hlod_selection, HlodGroup, HlodProxy, HlodSelection, HlodTree};
pub use hlod_bake::{bake_hlod_hierarchy_proxy, bake_hlod_proxy, HlodBakePlan, HlodBakeReport};
pub use ik::{
    place_foot, place_foot_on_terrain, probe_foot_contact, solve_two_bone, solve_two_bone_weighted,
    FootPlacement, IkResult, TerrainFootProbe,
};
pub use input::{Action, InputFrame, InputMap};
pub use instance_device::{submit_instance_updates, CpuInstanceDevice, InstanceBufferDevice};
pub use instance_presentation::InstancePresentation;
pub use instance_upload::{
    pack_instance_updates, InstanceDataRange, InstanceUploadQueue, PackedInstanceUpdate,
    INSTANCE_FLOATS,
};
pub use interpolation::{PoseInterpolator, RemotePose};
pub use jobs::{CancelToken, Job, JobError, JobPool};
pub use light_clusters::{
    ClusterLight, ClusterLightRecord, ClusteredLightFrame, LightClusters, LightGridLayout,
    LightGridStats, PackedLightClusters,
};
pub use local_light_selection::{select_local_lights, LocalLightSelection, MAX_SELECTED_LIGHTS};
pub use localization::{format_message, locale_id, LocalizationCatalog, PluralForm, PluralRule};
pub use material_local_lights::{
    LightSelectionStats, MaterialLightDiagnostics, MaterialLightSelector, MaterialLocalLights,
};
pub use material_shader::{INSTANCED_MATERIAL_FRAGMENT, INSTANCED_MATERIAL_VERTEX};
pub use memory::{MemoryKind, MemoryReservation, MemorySnapshot, MemoryTracker, MemoryUsage};
pub use mesh_collision::MeshCollision;
pub use mesh_draw_data::{MeshDrawData, MeshDrawRange, MESH_VERTEX_FLOATS};
pub use mesh_lod::MeshLodSelector;
pub use morph::{morph_and_skin_vertices, morph_vertices};
pub use multiplayer_client::{ClientPoll, MultiplayerClient};
pub use multiplayer_server::{
    MultiplayerPoll, MultiplayerRunner, MultiplayerServer, MultiplayerTick, RemoteDelivery,
    ServerAdvance,
};
pub use multiplayer_world::{MultiplayerWorld, WorldStep};
pub use navigation::{
    CrowdStep, NavAgent, NavAgentState, NavBuildSettings, NavCrowd, NavMesh, NavObstacle,
    NavObstacles, NavPath, NavPoint, NavQueryFilter, NavReachability, NavReachable,
};
pub use navigation_behavior_host::NavigationBehaviorHost;
pub use network_debug::NetworkStats;
pub use network_input::{GeneratedPlayerCommand, InputInbox, NetworkInput, PlayerCommand};
pub use network_session::{ConnectionKey, PlayerId, SessionEvent, SessionHost, SessionSettings};
pub use particles::{EmitterSettings, ParticleEmitter, ParticleInstance, ParticleStep};
pub use perception::{
    hear, perceived_contacts, ContactEvidence, ContactQuery, ContactSelection, ContactTracker,
    HeardTarget, HearingSensor, Noise, PerceptionContact, PerceptionSnapshot, SeenTarget,
    SenseTarget, SightSensor, SightSettings, SoundEvent,
};
pub use perception_behavior::{PerceptionActions, PerceptionBehaviorContext, PerceptionBindings};
pub use player_authority::{PlayerAuthority, PlayerPrediction, PlayerSnapshot, PlayerState};
pub use prediction::PredictionBuffer;
pub use quality::{QualitySettings, QualityTier};
pub use reflection_clouds::{
    reflection_cloud_pixels, GlReflectionClouds, REFLECTION_CLOUD_HEIGHT, REFLECTION_CLOUD_UNIT,
    REFLECTION_CLOUD_WIDTH,
};
pub use remote_players::{
    PlayerRespawnEvent, RemotePlayerBatch, RemotePlayerSample, RemotePlayerTracks, RemoteRoster,
    RemoteRosterEvent, MAX_REMOTE_SAMPLES,
};
pub use render_batches::{
    FrustumCullStats, InstanceBufferKey, InstanceBufferUpdate, InstanceUploadTracker, RenderBatch,
    RenderBatcher, RenderInstance, VegetationCullStats, VegetationRenderBinding,
};
pub use render_camera::{render_view_matrix, CameraLens, RenderCamera};
pub use render_order::{
    is_transparent_object, plan_render_passes, transparent_sort_depth, RenderPassPlan,
};
pub use render_surface::{resolve_render_surface, RenderSurface};
pub use replication::{
    ComponentChange, ComponentId, EntityId, ReplicaStore, ReplicationDelta, ReplicationSender,
    ReplicationWorld,
};
pub use retarget::Retargeter;
pub use retarget_map::RetargetMap;
pub use rigid_box::{
    BoxClosestPoints, BoxContact, BoxManifold, BoxRayHit, BoxSphereContact, BoxSphereSweepHit,
    BoxSweepHit, RigidBox, RigidBoxMaterial, RigidBoxWorld, WorldBoxRayHit, WorldBoxSweepHit,
};
pub use rigid_box::{
    BoxMotionContact, BoxMotionHit, WorldBoxMotionContact, WorldBoxMotionHit, WorldRigidBoxContact,
    WorldSphereSweepHit,
};
pub use rigid_box::{
    RigidCollisionFilter, RigidContactTracker, RigidContactTransition, RigidDebugContact,
    RigidDebugContactSource, RigidDebugSnapshot, RigidKineticEnergy, RigidStaticSurfaces,
    RigidStepStats,
};
pub use rigid_surface::{
    RigidSurfaceContact, RigidSurfaceSweepHit, RigidTerrainContact, RigidTerrainSweepHit,
};
pub use root_motion::{root_motion, RootMotion};
pub use route_navigation::RouteNavigator;
pub use save_game::{
    migrate_save, LoadedGameSession, LoadedSave, LoadedWorldChanges, SaveRecovery, SaveSlotInfo,
    SaveSlotState, SaveSource, SaveStore,
};
pub use scene_audio::{AudioStreamResolver, SceneAudio};
pub use scene_behavior::SceneBehaviorMachines;
pub use scene_behavior_bundle::{GraphBindingFinding, SceneBehaviorBundle};
pub use scene_behavior_document::SceneBehaviorDocument;
pub use scene_behavior_graph_document::SceneBehaviorGraphDocument;
pub use scene_behavior_mailbox::{BehaviorActionEvent, SceneBehaviorMailbox};
pub use scene_behavior_runtime::SceneBehaviorRuntime;
pub use scene_mesh_cache::{MeshBufferDevice, MeshSyncStats, SceneMeshCache};
pub use scene_occlusion::SceneOcclusionStats;
pub use scene_particles::{ParticleBatch, SceneParticles};
pub use scene_rigid_boxes::{SceneRigidBoxes, SceneRigidPoseBindings};
pub use scene_simulation::SceneSimulationLod;
pub use scene_terrain::{
    OrderedWorldTerrainFrame, SceneTerrain, TerrainFrame, WorldTerrainFrame, WorldTerrainStats,
    WorldTerrainView,
};
pub use scene_vegetation::{
    SceneVegetation, SceneVegetationBatches, SceneVegetationConfig, SceneVegetationFrame,
};
pub use server_peers::{ServerPeers, ServerPoll};
pub use session::{
    CheckpointFrame, PlaySession, PreparedOriginCheckpoint, StreamedBodyMigration,
    PLAYER_TRIGGER_ID,
};
pub use simulation_lod::{SimulationLod, SimulationLodConfig, SimulationStep, SimulationTier};
pub use skinning::{skin_vertices, SkinnedVertices};
pub use snapshot_channel::{SnapshotReceiver, SnapshotSender};
pub use spatial_origin::{localize_streamed_scene, rebase_collision_caches, rebase_physics_state};
pub use surface_mip_stream::SurfaceMipStream;
pub use surface_textures::{SurfaceTextureKey, SurfaceTextureSet};
pub use terrain_collision::TerrainCollision;
pub use terrain_residency::{
    BundleTerrainResidency, TerrainResidencyRefresh, TerrainResidencyStatus, TerrainResidencyStep,
};
pub use texture_mip_stream::{MipUpload, TextureMip, TextureMipDemand, TextureMipStream};
pub use texture_prefetch::{AsyncTextureMipSource, TextureMipWorkers};
pub use texture_projection::TextureProjection;
pub use timed_behavior_actions::TimedBehaviorActions;
pub use timeline::{cinematic_marker_id, CinematicTimeline, TimelineEvent, TimelinePlayer};
pub use tone_mapping::ToneMapper;
pub use transport::{DatagramPeer, DatagramSocket, Delivery};
pub use ui::{UiContent, UiDraw, UiEvent, UiInput, UiLayout, UiLength, UiNode, UiRect, UiTree};
pub use ui_io::UiDocument;
pub use vegetation_render::{VegetationRenderCache, VegetationRenderFrame};
pub use vegetation_stream::{
    VegetationStream, VegetationStreamMetrics, VegetationTerrainEdit, VegetationUpdate,
    VegetationVisibilityStats,
};
pub use vehicle::{VehicleConfig, VehicleController, VehicleInput, VehicleState};
pub use view_frustum::ViewFrustum;
pub use virtual_texture::{
    AsyncVirtualTextureStreamer, PageInstall, SceneVirtualTextureBindings, SceneVirtualTextures,
    TexturePage, VirtualMaterialMap, VirtualPageTable, VirtualPageUpload, VirtualTextureCache,
    VirtualTextureInfo, VirtualTextureStreamer,
};
pub use waypoints::{
    RouteCheckpoint, RouteGoal, RouteMode, RouteTransition, Waypoint, WaypointRoute,
};
pub use world_audit::{WorldAudit, WorldAuditOptions, WorldCellAudit};
pub use world_change_audit::WorldChangeAudit;
pub use world_change_layers::{WorldChangeLayer, WorldChangeLayers, WorldLayerEdit};
pub use world_changes::{WorldChangeHistory, WorldChangeIssue, WorldChangePatch, WorldChanges};
pub use world_hlod::{WorldHlodBundle, WorldHlodReport};
pub use world_hlod_cross::{
    CrossHlodProxy, CrossHlodSelection, WorldHlodCrossBundle, WorldHlodCrossReport,
};
pub use world_layer_history::WorldLayerHistory;
pub use world_layer_validation::{PreparedWorldLayers, WorldLayerValidation};
pub use world_loader::{LoadOutcome, LoadResult, LoadTiming, WorldLoader};
pub use world_mesh_cache::{WorldMeshCache, WorldMeshCacheBudget, WorldMeshCacheStats};
pub use world_patch_validation::{PreparedWorldPatch, WorldPatchValidation};
pub use world_residency::{WorldMemoryDecision, WorldMemoryGovernor, WorldMemoryPolicy};
pub use world_runtime::{
    StreamedWorld, WorldBudgetExclusion, WorldCellDiagnostics, WorldCellState, WorldDiagnostics,
    WorldStreamOptions, WorldUpdate,
};
pub use world_store::{
    WorldBundle, WorldCellStore, WorldExportCellPlan, WorldExportPlan, WorldGraphObjects,
};
pub use world_stream::{
    StreamAction, StreamConfig, StreamPlan, StreamRequest, WorldObserverMotion, WorldPrediction,
    WorldStreamer,
};
pub use world_stream_metrics::WorldStreamMetrics;
pub use world_terrain_cache::{WorldTerrainCache, WorldTerrainCacheStats};
pub use world_traversal::{
    verify_world_traversal, WorldTraversalChurnKind, WorldTraversalChurnLimits,
    WorldTraversalChurnViolation, WorldTraversalLoadPeak, WorldTraversalLoadViolation,
    WorldTraversalMemoryKind, WorldTraversalMemoryLimits, WorldTraversalMemoryViolation,
    WorldTraversalMotion, WorldTraversalReport, WorldTraversalStop, WorldTraversalStopReport,
    WorldTraversalTimeViolation,
};

// Resource revisions distinguish recycled OpenGL names across device lifetimes.
fn gl_resource_revision() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
