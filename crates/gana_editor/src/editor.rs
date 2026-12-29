use crate::math::{segment_distance, Camera, AXES, V3};
use gana_core::{Affine, Material, MeshAsset, Scene, SceneObject, Transform};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const PANEL_SHIFT: i32 = 48;
pub const TOP: i32 = 52 + PANEL_SHIFT;
pub const BOTTOM: i32 = 28;
pub const PANEL: i32 = 260;
pub type ScreenPoint = (f32, f32);
pub type Gizmo = (ScreenPoint, [ScreenPoint; 3]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    NewSceneFolder,
    MoveToNewSceneFolder,
    MoveToSceneFolder,
    RemoveFromSceneFolder,
    RenameSceneFolder,
    DeleteSceneFolder,
    UiNew,
    UiPreview,
    UiImage,
    PreviewUiLocalization,
    ClearUiLocalizationPreview,
    EditLocalizationLocale,
    EditLocalizationKey,
    EditLocalizationText,
    EditLocalizationFallback,
    CycleLocalizationForm,
    CycleLocalizationRule,
    SetLocalizationEntry,
    LoadLocalizationEntry,
    RemoveLocalizationEntry,
    UiLocalizationKey,
    ClearUiLocalizationKey,
    BindLocalization,
    EditSceneLocalization,
    RemoveSceneLocalization,
    OpenLocalization,
    SaveLocalization,
    UiImageId,
    UiWidthFill,
    UiHeightFill,
    UiWidthFraction,
    UiHeightFraction,
    UiAnchorX,
    UiAnchorY,
    UiOpen,
    UiSave,
    UiBind,
    UiEditScene,
    UiUnbind,
    UiPanel,
    UiLabel,
    UiButton,
    UiNext,
    UiParent,
    UiDelete,
    UiLayout,
    UiText,
    UiWidth,
    UiHeight,
    UiX,
    UiY,
    UiPadding,
    UiGap,
    UiRed,
    UiGreen,
    UiBlue,
    UiAlpha,
    UiVisible,
    UiEnabled,
    PlayScene,
    ExportPlayer,
    PreviewAudio,
    StopAudioPreview,
    AttachAudio,
    ShowAudioInspector,
    PreviewSelectedAudio,
    NextEmbeddedAudio,
    BakeTopDecal,
    BakeViewDecal,
    EditViewDecalSize(usize),
    ResetViewDecalSize,
    UseDecalTexture,
    ClearDecalTexture,
    ImportDecalTexture,
    ToggleDecalProjector,
    FreezeDecalProjector,
    ReleaseDecalProjector,
    NudgeDecalProjector(usize, bool),
    RotateDecalProjector(usize, bool),
    BakeFrozenDecal,
    SelectObjectParent,
    EditDecalTint(usize),
    ResetDecalTint,
    EditDecalSurface(usize),
    ResetDecalSurface,
    ShowParticleInspector,
    ToggleParticleEmitter,
    ToggleParticleAutostart,
    ToggleParticleSprite,
    ImportParticleSprite,
    ClearParticleSprite,
    ToggleParticlePreview,
    RestartParticlePreview,
    BurstParticlePreview,
    PauseParticlePreview,
    StepParticlePreview,
    EditParticle(usize),
    ToggleAudioTrigger,
    ToggleAudioLoop,
    ToggleAudioSpatial,
    EditAudioGain,
    EditAudioPitch,
    EditAudioMinDistance,
    EditAudioMaxDistance,
    CycleAudioBus,
    RemoveAudio,
    ToggleAudioZone,
    ExpandAudioZone,
    ContractAudioZone,
    EditAudioZone(usize),
    SetPlayerStart,
    ClearPlayerStart,
    EditCinematicDuration,
    PreviewCinematicTime,
    SelectCinematicMarker,
    RemoveSelectedCinematicMarker,
    EditSelectedCinematicMarkerName,
    EditSelectedCinematicMarkerTime,
    AddCinematicMarker,
    RemoveCinematicMarker,
    EditCinematicMarkerName,
    EditCinematicMarkerTime,
    BindSceneCinematic,
    EditSceneCinematic,
    RemoveSceneCinematic,
    PlaySceneCinematic,
    SaveCinematicTimeline,
    LoadCinematicTimeline,
    PlayCinematicTimeline,
    StopCinematicCamera,
    ToggleCameraSequencePlayback,
    EditCameraSequence(usize),
    RemoveSelectedCameraKey,
    SaveCameraSequence,
    LoadCameraSequence,
    CaptureCameraKey,
    PreviewCameraSequence,
    CycleCameraInterpolation,
    ClearCameraSequence,
    SetSceneCamera,
    ClearSceneCamera,
    ViewSceneCamera,
    EditSceneCamera(usize),
    TogglePlayerCrosshair,
    ToggleInteractionPrompt,
    PausePlay,
    StopPlay,
    StepPlay,
    AddBoxCollider,
    AddDistanceLimit,
    ToggleMeshRayCollider,
    ToggleColliderTrigger,
    RemoveBoxCollider,
    GrowBoxCollider,
    ShrinkBoxCollider,
    ToggleDynamicBox,
    IncreaseBoxMass,
    DecreaseBoxMass,
    ToggleBoxBounce,
    ToggleBoxBuoyancy,
    IncreaseWaterDensity,
    DecreaseWaterDensity,
    ToggleWaterDrag,
    TogglePhysicsDebug,
    ToggleBloom,
    ToggleViewportDiagnostics,
    ToggleGrid,
    ToggleAdaptiveResolution,
    CycleAdaptiveTarget,
    ToggleContactShading,
    GraphEditor,
    GraphOpen,
    GraphSave,
    HlodCreate,
    HlodBake,
    HlodBakeSimplified,
    HlodBakeAll,
    HlodCancelBake,
    HlodOpen,
    HlodSave,
    HlodToggle,
    HlodRemove,
    HlodFarther,
    HlodNearer,
    HlodRefresh,
    HlodValidate,
    GraphValidate,
    GraphStart,
    GraphTick,
    GraphAddStart,
    GraphAddTick,
    GraphAddInteract,
    GraphAddObjectInteract,
    GraphAddUiClick,
    GraphAddNamedCinematicMarker,
    GraphAddCinematicMarker,
    GraphRunCinematicMarker,
    GraphAddSceneCinematic,
    GraphAddUiVisible,
    GraphAddLocale,
    GraphRunUiClick,
    GraphAddTickCount,
    GraphAddEveryTicks,
    GraphAddAfterTicks,
    GraphAddNumber,
    GraphAddBool,
    GraphAddGet,
    GraphAddSet,
    GraphAddAdd,
    GraphAddSubtract,
    GraphAddMultiply,
    GraphAddDivide,
    GraphAddNot,
    GraphAddAnd,
    GraphAddOr,
    GraphAddGreater,
    GraphAddBranch,
    GraphAddEmit,
    GraphAddVisible,
    GraphAddSunIntensity,
    GraphDelete,
    GraphIncrease,
    GraphDecrease,
    GraphBind,
    GraphEditScene,
    GraphUnbind,
    GraphReset,
    GraphUndo,
    GraphRedo,
    GraphDisconnect,
    GraphSetValue,
    WorldExportIndex,
    WorldExportBundle,
    WorldPreview,
    CharacterPreview,
    WorldLargerCells,
    WorldSmallerCells,
    BuildTerrainNavigation,
    ClearNavigationPreview,
    SaveNavigationPreview,
    LoadNavigationPreview,
    New,
    Open,
    Save,
    SaveAs,
    OpenBundle,
    SaveBundleAs,
    AddCube,
    AddTerrain,
    AddWater,
    ToggleWaterWaves,
    GentleWaterWaves,
    RoughWaterWaves,
    FlatWaterWaves,
    IncreaseWaterWaveHeight,
    DecreaseWaterWaveHeight,
    IncreaseWaterWaveSpeed,
    DecreaseWaterWaveSpeed,
    ScaleWaterWavelength(bool),
    RotateWaterWaves(bool),
    NextWaterWave,
    AddWaterWave,
    RemoveWaterWave,
    EditWaterWave(usize),
    ShowWaterInspector,
    PauseWaterPreview,
    StepWaterPreview,
    ImportHeightmap,
    ExportHeightmap,
    SculptRaise,
    SculptLower,
    SculptSmooth,
    SculptFlatten,
    PaintTerrain,
    PaintBase,
    PaintGrass,
    PaintSoil,
    PaintRock,
    PaintVegetation,
    EraseVegetation,
    ResetVegetationDensity,
    ImportLayerImage,
    ClearLayerImage,
    FewerTiles,
    MoreTiles,
    DropToTerrain,
    ScatterOnTerrain,
    ScatterMore,
    ScatterLess,
    ScatterWider,
    ScatterNarrower,
    ScatterSteeper,
    ScatterFlatter,
    ScatterMoreSpacing,
    ScatterLessSpacing,
    ScatterVariationUp,
    ScatterVariationDown,
    ScatterNextSeed,
    GenerateTerrainHills,
    ErodeTerrain,
    ErodeConnectedTerrain,
    CancelTerrainErosion,
    NextTerrainSeed,
    TerrainAmplitudeUp,
    TerrainAmplitudeDown,
    TerrainWavelengthUp,
    TerrainWavelengthDown,
    DrawTerrainPath,
    FinishTerrainPath,
    CancelTerrainPath,
    RemovePathPoint,
    WiderTerrainPath,
    NarrowerTerrainPath,
    SculptExit,
    BrushLarger,
    BrushSmaller,
    Duplicate,
    Delete,
    Undo,
    Redo,
    Focus,
    Move,
    Rotate,
    Scale,
    ToggleSnap,
    SetParent,
    ClearParent,
    SetParentLocal,
    ClearParentLocal,
    ImportMesh,
    ImportModelSections,
    BuildVirtualTexture(gana_core::TextureUsage),
    GenerateLod,
    IncreaseLodDistance,
    DecreaseLodDistance,
    RemoveLodChain,
    ReimportSource,
    RelinkSource,
    InspectDependencies,
    OpenAssetFolder,
    OpenPagedCatalog,
    ShowProjectAssets,
    RefreshProjectAssets,
    IndexProjectModel,
    InspectProjectImpact,
    InspectDependencyImpact,
    SaveDependencyIndex,
    InspectDiskDependencyImpact,
    SaveProjectRegistry,
    SaveProjectRegistryAs,
    LoadProjectRegistry,
    IndexAllProjectModels,
    CancelProjectIndex,
    StartProjectWatch,
    StopProjectWatch,
    ReviewProjectChanges,
    DismissProjectChanges,
    ReviewAffectedSceneSources,
    ReimportAffectedSceneSources,
    ToggleAutomaticSceneReimport,
    CancelSceneReimport,
    SavePrefab,
    PlacePrefab,
    SyncPrefab,
    RevertPrefab,
    ApplyPrefab,
    TogglePrefabAutoSync,
    SceneLighting,
    EnvironmentLighting,
    PostProcessing,
    AddPointLight,
    EditPointLights,
    NextPointLight,
    DeletePointLight,
    AddSpotLight,
    EditSpotLights,
    NextSpotLight,
    DeleteSpotLight,
    AimSpotLight,
    DockLeft,
    DockRight,
    TogglePanels,
    ToggleScenePanel,
    ToggleInspectorPanel,
    DockInspectorLeft,
    DockInspectorRight,
    JoinInspector,
    FloatInspector,
    DetachInspector,
    ResetLayout,
}

pub static COMMANDS: [(Command, &str, &str); 437] = [
    (Command::ToggleGrid, "Toggle viewport grid", ""),
    (
        Command::GraphAddNamedCinematicMarker,
        "Add graph selected cinematic marker event",
        "",
    ),
    (
        Command::GraphAddCinematicMarker,
        "Add graph cinematic marker event",
        "",
    ),
    (
        Command::GraphRunCinematicMarker,
        "Run graph cinematic marker",
        "",
    ),
    (
        Command::GraphAddSceneCinematic,
        "Add graph play scene cinematic",
        "",
    ),
    (
        Command::GraphAddUiVisible,
        "Add graph set UI visibility",
        "",
    ),
    (Command::GraphAddLocale, "Add graph set selected locale", ""),
    (Command::UiImage, "Add UI image from selection", ""),
    (
        Command::PreviewUiLocalization,
        "Preview UI localization",
        "",
    ),
    (
        Command::ClearUiLocalizationPreview,
        "Clear UI localization preview",
        "",
    ),
    (
        Command::EditLocalizationLocale,
        "Edit localization locale",
        "",
    ),
    (Command::EditLocalizationKey, "Edit localization key", ""),
    (Command::EditLocalizationText, "Edit localization text", ""),
    (
        Command::EditLocalizationFallback,
        "Edit localization fallback locale",
        "",
    ),
    (
        Command::CycleLocalizationForm,
        "Cycle localization plural form",
        "",
    ),
    (
        Command::CycleLocalizationRule,
        "Cycle localization plural rule",
        "",
    ),
    (Command::SetLocalizationEntry, "Set localization entry", ""),
    (
        Command::LoadLocalizationEntry,
        "Load localization entry",
        "",
    ),
    (
        Command::RemoveLocalizationEntry,
        "Remove localization entry",
        "",
    ),
    (Command::UiLocalizationKey, "Edit UI translation key", ""),
    (
        Command::ClearUiLocalizationKey,
        "Clear UI translation key",
        "",
    ),
    (
        Command::BindLocalization,
        "Bind localization catalog to scene",
        "",
    ),
    (
        Command::EditSceneLocalization,
        "Edit scene localization catalog",
        "",
    ),
    (
        Command::RemoveSceneLocalization,
        "Remove scene localization catalog",
        "",
    ),
    (Command::OpenLocalization, "Open localization catalog", ""),
    (Command::SaveLocalization, "Save localization catalog", ""),
    (Command::UiImageId, "Edit UI image ID", ""),
    (Command::UiWidthFill, "Fill UI width", ""),
    (Command::UiHeightFill, "Fill UI height", ""),
    (Command::UiWidthFraction, "Edit UI width fraction", ""),
    (Command::UiHeightFraction, "Edit UI height fraction", ""),
    (Command::UiAnchorX, "Edit UI X anchor", ""),
    (Command::UiAnchorY, "Edit UI Y anchor", ""),
    (Command::UiPreview, "Toggle UI preview", ""),
    (Command::GraphAddUiClick, "Add graph UI click event", ""),
    (Command::GraphRunUiClick, "Run graph UI click", ""),
    (Command::UiNew, "New UI document", ""),
    (Command::UiOpen, "Open UI document", ""),
    (Command::UiSave, "Save UI document", ""),
    (Command::UiBind, "Bind UI to scene", ""),
    (Command::UiEditScene, "Edit scene UI", ""),
    (Command::UiUnbind, "Remove scene UI", ""),
    (Command::UiPanel, "Add UI panel", ""),
    (Command::UiLabel, "Add UI label", ""),
    (Command::UiButton, "Add UI button", ""),
    (Command::UiNext, "Select next UI node", ""),
    (Command::UiParent, "Select UI parent", ""),
    (Command::UiDelete, "Delete UI node", ""),
    (Command::UiLayout, "Cycle UI panel layout", ""),
    (Command::UiText, "Edit UI text", ""),
    (Command::UiWidth, "Edit UI width", ""),
    (Command::UiHeight, "Edit UI height", ""),
    (Command::UiX, "Edit UI X offset", ""),
    (Command::UiY, "Edit UI Y offset", ""),
    (Command::UiPadding, "Edit UI padding", ""),
    (Command::UiGap, "Edit UI gap", ""),
    (Command::UiRed, "Edit UI red", ""),
    (Command::UiGreen, "Edit UI green", ""),
    (Command::UiBlue, "Edit UI blue", ""),
    (Command::UiAlpha, "Edit UI alpha", ""),
    (Command::UiVisible, "Toggle UI visibility", ""),
    (Command::UiEnabled, "Toggle UI enabled", ""),
    (
        Command::SaveNavigationPreview,
        "Save terrain navigation",
        "",
    ),
    (
        Command::LoadNavigationPreview,
        "Load terrain navigation",
        "",
    ),
    (
        Command::BuildTerrainNavigation,
        "Build terrain navigation preview",
        "",
    ),
    (
        Command::ClearNavigationPreview,
        "Clear navigation preview",
        "",
    ),
    (Command::WorldPreview, "Preview world bundle", ""),
    (Command::CharacterPreview, "Preview animated character", ""),
    (Command::WorldExportBundle, "Export world bundle", ""),
    (Command::WorldExportIndex, "Export world index", ""),
    (Command::WorldLargerCells, "Increase world cell size", ""),
    (Command::WorldSmallerCells, "Decrease world cell size", ""),
    (Command::PlayScene, "Play scene", ""),
    (Command::ExportPlayer, "Export playable game", ""),
    (Command::PreviewAudio, "Preview WAV audio", ""),
    (Command::StopAudioPreview, "Stop audio preview", ""),
    (Command::AttachAudio, "Attach audio to selection", ""),
    (
        Command::ShowAudioInspector,
        "Edit selected audio inspector",
        "",
    ),
    (Command::PreviewSelectedAudio, "Preview selected audio", ""),
    (Command::NextEmbeddedAudio, "Use next audio clip", ""),
    (Command::BakeTopDecal, "Bake top decal on selected mesh", ""),
    (Command::BakeViewDecal, "Bake decal at view center", ""),
    (Command::EditViewDecalSize(0), "Edit view decal width", ""),
    (Command::EditViewDecalSize(1), "Edit view decal height", ""),
    (Command::EditViewDecalSize(2), "Edit view decal depth", ""),
    (Command::ResetViewDecalSize, "Reset view decal size", ""),
    (
        Command::UseDecalTexture,
        "Use selected mesh base texture for decals",
        "",
    ),
    (Command::ClearDecalTexture, "Clear decal texture", ""),
    (Command::ImportDecalTexture, "Import decal PNG texture", ""),
    (Command::EditDecalTint(0), "Edit decal red", ""),
    (Command::EditDecalTint(1), "Edit decal green", ""),
    (Command::EditDecalTint(2), "Edit decal blue", ""),
    (Command::EditDecalTint(3), "Edit decal opacity", ""),
    (Command::ResetDecalTint, "Reset decal tint", ""),
    (
        Command::EditDecalSurface(0),
        "Edit decal surface offset",
        "",
    ),
    (
        Command::EditDecalSurface(1),
        "Edit decal minimum facing",
        "",
    ),
    (
        Command::ResetDecalSurface,
        "Reset decal surface settings",
        "",
    ),
    (
        Command::ToggleDecalProjector,
        "Toggle view decal projector",
        "",
    ),
    (
        Command::FreezeDecalProjector,
        "Freeze view decal projector",
        "",
    ),
    (
        Command::ReleaseDecalProjector,
        "Release view decal projector",
        "",
    ),
    (
        Command::NudgeDecalProjector(0, false),
        "Move decal projector left",
        "",
    ),
    (
        Command::NudgeDecalProjector(0, true),
        "Move decal projector right",
        "",
    ),
    (
        Command::NudgeDecalProjector(1, false),
        "Move decal projector down",
        "",
    ),
    (
        Command::NudgeDecalProjector(1, true),
        "Move decal projector up",
        "",
    ),
    (
        Command::NudgeDecalProjector(2, false),
        "Move decal projector forward",
        "",
    ),
    (
        Command::NudgeDecalProjector(2, true),
        "Move decal projector backward",
        "",
    ),
    (
        Command::RotateDecalProjector(0, false),
        "Rotate decal projector negative X",
        "",
    ),
    (
        Command::RotateDecalProjector(0, true),
        "Rotate decal projector positive X",
        "",
    ),
    (
        Command::RotateDecalProjector(1, false),
        "Rotate decal projector negative Y",
        "",
    ),
    (
        Command::RotateDecalProjector(1, true),
        "Rotate decal projector positive Y",
        "",
    ),
    (
        Command::RotateDecalProjector(2, false),
        "Rotate decal projector negative Z",
        "",
    ),
    (
        Command::RotateDecalProjector(2, true),
        "Rotate decal projector positive Z",
        "",
    ),
    (Command::BakeFrozenDecal, "Bake frozen decal projector", ""),
    (Command::SelectObjectParent, "Select object parent", ""),
    (
        Command::ShowParticleInspector,
        "Edit selected particle inspector",
        "",
    ),
    (
        Command::ToggleParticleEmitter,
        "Toggle selected particle emitter",
        "",
    ),
    (
        Command::ToggleParticleAutostart,
        "Toggle particle autostart",
        "",
    ),
    (Command::ToggleParticleSprite, "Toggle particle sprite", ""),
    (
        Command::ImportParticleSprite,
        "Import particle sprite PNG",
        "",
    ),
    (
        Command::ClearParticleSprite,
        "Clear custom particle sprite",
        "",
    ),
    (
        Command::ToggleParticlePreview,
        "Toggle selected particle preview",
        "",
    ),
    (
        Command::RestartParticlePreview,
        "Restart selected particle preview",
        "",
    ),
    (
        Command::BurstParticlePreview,
        "Burst selected particle preview",
        "",
    ),
    (
        Command::PauseParticlePreview,
        "Pause or resume particle preview",
        "",
    ),
    (Command::StepParticlePreview, "Step particle preview", ""),
    (Command::EditParticle(0), "Edit particle emission rate", ""),
    (Command::EditParticle(1), "Edit particle capacity", ""),
    (Command::EditParticle(2), "Edit particle seed", ""),
    (
        Command::EditParticle(25),
        "Edit particle inherited velocity",
        "",
    ),
    (
        Command::EditParticle(26),
        "Edit particle emission radius",
        "",
    ),
    (
        Command::ToggleAudioTrigger,
        "Toggle audio interaction start",
        "",
    ),
    (Command::ToggleAudioLoop, "Toggle audio looping", ""),
    (Command::ToggleAudioSpatial, "Toggle spatial audio", ""),
    (Command::EditAudioGain, "Edit audio gain", ""),
    (Command::EditAudioPitch, "Edit audio pitch", ""),
    (
        Command::EditAudioMinDistance,
        "Edit audio minimum distance",
        "",
    ),
    (
        Command::EditAudioMaxDistance,
        "Edit audio maximum distance",
        "",
    ),
    (Command::CycleAudioBus, "Cycle audio bus", ""),
    (Command::RemoveAudio, "Remove selected audio", ""),
    (Command::ToggleAudioZone, "Toggle selected audio zone", ""),
    (Command::ExpandAudioZone, "Expand selected audio zone", ""),
    (
        Command::ContractAudioZone,
        "Contract selected audio zone",
        "",
    ),
    (
        Command::EditAudioZone(0),
        "Edit audio zone inner radius",
        "",
    ),
    (
        Command::EditAudioZone(1),
        "Edit audio zone outer radius",
        "",
    ),
    (Command::EditAudioZone(2), "Edit audio zone wet level", ""),
    (Command::EditAudioZone(3), "Edit audio zone feedback", ""),
    (Command::SetPlayerStart, "Set player start from view", ""),
    (Command::ClearPlayerStart, "Clear player start", ""),
    (
        Command::EditCinematicDuration,
        "Edit cinematic duration",
        "",
    ),
    (
        Command::PreviewCinematicTime,
        "Preview cinematic at time",
        "",
    ),
    (
        Command::SelectCinematicMarker,
        "Select cinematic marker number",
        "",
    ),
    (
        Command::RemoveSelectedCinematicMarker,
        "Remove selected cinematic marker",
        "",
    ),
    (
        Command::EditSelectedCinematicMarkerName,
        "Edit selected cinematic marker name",
        "",
    ),
    (
        Command::EditSelectedCinematicMarkerTime,
        "Edit selected cinematic marker time",
        "",
    ),
    (
        Command::AddCinematicMarker,
        "Add cinematic marker at preview time",
        "",
    ),
    (
        Command::RemoveCinematicMarker,
        "Remove last cinematic marker",
        "",
    ),
    (
        Command::EditCinematicMarkerName,
        "Edit last cinematic marker name",
        "",
    ),
    (
        Command::EditCinematicMarkerTime,
        "Edit last cinematic marker time",
        "",
    ),
    (
        Command::ToggleCameraSequencePlayback,
        "Toggle camera sequence playback",
        "",
    ),
    (
        Command::EditCameraSequence(0),
        "Preview camera sequence at time",
        "",
    ),
    (
        Command::EditCameraSequence(1),
        "Edit last camera key time",
        "",
    ),
    (
        Command::EditCameraSequence(2),
        "Edit last camera key field of view",
        "",
    ),
    (
        Command::EditCameraSequence(3),
        "Edit last camera key roll degrees",
        "",
    ),
    (
        Command::EditCameraSequence(4),
        "Select camera key number",
        "",
    ),
    (
        Command::EditCameraSequence(5),
        "Edit selected camera key time",
        "",
    ),
    (
        Command::EditCameraSequence(6),
        "Edit selected camera key field of view",
        "",
    ),
    (
        Command::EditCameraSequence(7),
        "Edit selected camera key roll degrees",
        "",
    ),
    (
        Command::RemoveSelectedCameraKey,
        "Remove selected camera key",
        "",
    ),
    (
        Command::EditCameraSequence(8),
        "Edit selected camera key X",
        "",
    ),
    (
        Command::EditCameraSequence(9),
        "Edit selected camera key Y",
        "",
    ),
    (
        Command::EditCameraSequence(10),
        "Edit selected camera key Z",
        "",
    ),
    (
        Command::EditCameraSequence(11),
        "Edit selected camera key yaw degrees",
        "",
    ),
    (
        Command::EditCameraSequence(12),
        "Edit selected camera key pitch degrees",
        "",
    ),
    (
        Command::BindSceneCinematic,
        "Bind cinematic timeline to scene",
        "",
    ),
    (
        Command::EditSceneCinematic,
        "Edit scene cinematic timeline",
        "",
    ),
    (
        Command::RemoveSceneCinematic,
        "Remove scene cinematic timeline",
        "",
    ),
    (
        Command::PlaySceneCinematic,
        "Play scene cinematic timeline",
        "",
    ),
    (
        Command::SaveCinematicTimeline,
        "Save cinematic timeline",
        "",
    ),
    (
        Command::LoadCinematicTimeline,
        "Load cinematic timeline",
        "",
    ),
    (
        Command::PlayCinematicTimeline,
        "Play cinematic timeline",
        "",
    ),
    (Command::StopCinematicCamera, "Stop cinematic camera", ""),
    (Command::SaveCameraSequence, "Save camera sequence", ""),
    (Command::LoadCameraSequence, "Load camera sequence", ""),
    (Command::CaptureCameraKey, "Capture camera sequence key", ""),
    (
        Command::PreviewCameraSequence,
        "Preview camera sequence midpoint",
        "",
    ),
    (
        Command::CycleCameraInterpolation,
        "Cycle camera sequence interpolation",
        "",
    ),
    (Command::ClearCameraSequence, "Clear camera sequence", ""),
    (Command::SetSceneCamera, "Set scene camera from view", ""),
    (Command::ClearSceneCamera, "Clear scene camera", ""),
    (Command::ViewSceneCamera, "View scene camera", ""),
    (Command::EditSceneCamera(0), "Edit scene camera X", ""),
    (Command::EditSceneCamera(1), "Edit scene camera Y", ""),
    (Command::EditSceneCamera(2), "Edit scene camera Z", ""),
    (
        Command::EditSceneCamera(3),
        "Edit scene camera yaw degrees",
        "",
    ),
    (
        Command::EditSceneCamera(4),
        "Edit scene camera pitch degrees",
        "",
    ),
    (
        Command::TogglePlayerCrosshair,
        "Toggle player crosshair",
        "",
    ),
    (
        Command::ToggleInteractionPrompt,
        "Toggle interaction prompt",
        "",
    ),
    (Command::PausePlay, "Pause or resume play", ""),
    (Command::StopPlay, "Stop play", "Esc"),
    (Command::StepPlay, "Step play", "."),
    (Command::AddBoxCollider, "Add box collider", ""),
    (Command::AddDistanceLimit, "Add box distance limit", ""),
    (
        Command::ToggleMeshRayCollider,
        "Toggle mesh ray collider",
        "",
    ),
    (Command::ToggleColliderTrigger, "Toggle box trigger", ""),
    (Command::RemoveBoxCollider, "Remove box collider", ""),
    (Command::GrowBoxCollider, "Increase box collider size", ""),
    (Command::ShrinkBoxCollider, "Decrease box collider size", ""),
    (Command::ToggleDynamicBox, "Toggle dynamic box", ""),
    (Command::IncreaseBoxMass, "Increase box mass", ""),
    (Command::DecreaseBoxMass, "Decrease box mass", ""),
    (Command::ToggleBoxBounce, "Toggle box bounce", ""),
    (Command::ToggleBoxBuoyancy, "Toggle box buoyancy", ""),
    (
        Command::IncreaseWaterDensity,
        "Increase box water density ratio",
        "",
    ),
    (
        Command::DecreaseWaterDensity,
        "Decrease box water density ratio",
        "",
    ),
    (Command::ToggleWaterDrag, "Toggle box water drag", ""),
    (Command::TogglePhysicsDebug, "Toggle physics debug", ""),
    (Command::ToggleBloom, "Toggle viewport bloom", ""),
    (
        Command::ToggleViewportDiagnostics,
        "Toggle viewport diagnostics",
        "",
    ),
    (
        Command::ToggleAdaptiveResolution,
        "Toggle adaptive viewport resolution",
        "",
    ),
    (
        Command::CycleAdaptiveTarget,
        "Cycle adaptive resolution target FPS",
        "",
    ),
    (
        Command::ToggleContactShading,
        "Toggle viewport contact shading",
        "",
    ),
    (Command::GraphEditor, "Toggle graph editor", ""),
    (Command::GraphOpen, "Open graph", ""),
    (Command::GraphSave, "Save graph", ""),
    (Command::HlodCreate, "Create HLOD from selected root", ""),
    (Command::HlodBake, "Bake selected HLOD proxy", ""),
    (Command::HlodBakeAll, "Bake all HLOD proxies", ""),
    (Command::HlodCancelBake, "Cancel HLOD bake", ""),
    (
        Command::HlodBakeSimplified,
        "Bake simplified HLOD proxy",
        "",
    ),
    (Command::HlodOpen, "Open HLOD document", ""),
    (Command::HlodSave, "Save HLOD document", ""),
    (Command::HlodToggle, "Toggle HLOD preview", ""),
    (Command::HlodRemove, "Remove selected HLOD group", ""),
    (Command::HlodFarther, "Increase selected HLOD distance", ""),
    (Command::HlodNearer, "Decrease selected HLOD distance", ""),
    (Command::HlodValidate, "Validate HLOD document", ""),
    (
        Command::HlodRefresh,
        "Refresh selected HLOD proxy transform",
        "",
    ),
    (Command::GraphValidate, "Validate graph", ""),
    (Command::GraphStart, "Run graph start", ""),
    (Command::GraphTick, "Run graph tick", ""),
    (Command::GraphAddStart, "Add graph start node", ""),
    (Command::GraphAddTick, "Add graph tick node", ""),
    (Command::GraphAddInteract, "Add graph interact event", ""),
    (
        Command::GraphAddObjectInteract,
        "Add graph object interact event",
        "",
    ),
    (Command::GraphAddTickCount, "Add graph tick count", ""),
    (Command::GraphAddEveryTicks, "Add graph every ticks", ""),
    (Command::GraphAddAfterTicks, "Add graph after ticks", ""),
    (Command::GraphAddNumber, "Add graph number node", ""),
    (Command::GraphAddBool, "Add graph boolean node", ""),
    (Command::GraphAddGet, "Add graph get variable", ""),
    (Command::GraphAddSet, "Add graph set variable", ""),
    (Command::GraphAddAdd, "Add graph addition", ""),
    (Command::GraphAddSubtract, "Add graph subtraction", ""),
    (Command::GraphAddMultiply, "Add graph multiplication", ""),
    (Command::GraphAddDivide, "Add graph division", ""),
    (Command::GraphAddNot, "Add graph not", ""),
    (Command::GraphAddAnd, "Add graph and", ""),
    (Command::GraphAddOr, "Add graph or", ""),
    (Command::GraphAddGreater, "Add graph comparison", ""),
    (Command::GraphAddBranch, "Add graph branch", ""),
    (Command::GraphAddEmit, "Add graph signal", ""),
    (Command::GraphAddVisible, "Add graph set visibility", ""),
    (
        Command::GraphAddSunIntensity,
        "Add graph set sun intensity",
        "",
    ),
    (Command::GraphDelete, "Delete graph node", ""),
    (Command::GraphIncrease, "Increase graph value", ""),
    (Command::GraphDecrease, "Decrease graph value", ""),
    (Command::GraphBind, "Bind graph to scene", ""),
    (Command::GraphEditScene, "Edit scene graph", ""),
    (Command::GraphUnbind, "Remove scene graph", ""),
    (Command::GraphReset, "Reset graph preview", ""),
    (Command::GraphUndo, "Undo graph edit", ""),
    (Command::GraphRedo, "Redo graph edit", ""),
    (Command::GraphDisconnect, "Disconnect graph node", ""),
    (Command::GraphSetValue, "Set graph value", ""),
    (Command::New, "New scene", "Ctrl+N"),
    (Command::Open, "Open scene", "Ctrl+O"),
    (Command::Save, "Save scene", "Ctrl+S"),
    (Command::SaveAs, "Save scene as", "Ctrl+Shift+S"),
    (Command::OpenBundle, "Open scene bundle", ""),
    (Command::SaveBundleAs, "Save scene as bundle", ""),
    (Command::AddCube, "Add cube", ""),
    (Command::AddTerrain, "Add terrain", ""),
    (Command::AddWater, "Add water surface", ""),
    (
        Command::ToggleWaterWaves,
        "Toggle selected water wave preview",
        "",
    ),
    (Command::GentleWaterWaves, "Use gentle water waves", ""),
    (Command::RoughWaterWaves, "Use rough water waves", ""),
    (Command::FlatWaterWaves, "Use flat water", ""),
    (
        Command::IncreaseWaterWaveHeight,
        "Increase water wave height",
        "",
    ),
    (
        Command::DecreaseWaterWaveHeight,
        "Decrease water wave height",
        "",
    ),
    (
        Command::IncreaseWaterWaveSpeed,
        "Increase water wave speed",
        "",
    ),
    (
        Command::DecreaseWaterWaveSpeed,
        "Decrease water wave speed",
        "",
    ),
    (
        Command::ScaleWaterWavelength(true),
        "Increase water wavelength",
        "",
    ),
    (
        Command::ScaleWaterWavelength(false),
        "Decrease water wavelength",
        "",
    ),
    (
        Command::RotateWaterWaves(true),
        "Rotate water waves positive",
        "",
    ),
    (
        Command::RotateWaterWaves(false),
        "Rotate water waves negative",
        "",
    ),
    (Command::NextWaterWave, "Select next water wave", ""),
    (Command::AddWaterWave, "Add scene water wave", ""),
    (Command::RemoveWaterWave, "Remove selected water wave", ""),
    (Command::EditWaterWave(0), "Edit water wave amplitude", ""),
    (Command::EditWaterWave(1), "Edit water wave wavelength", ""),
    (Command::EditWaterWave(2), "Edit water wave speed", ""),
    (Command::EditWaterWave(3), "Edit water wave direction", ""),
    (Command::EditWaterWave(4), "Edit water wave phase", ""),
    (Command::ShowWaterInspector, "Show water wave inspector", ""),
    (Command::PauseWaterPreview, "Pause water wave preview", ""),
    (Command::StepWaterPreview, "Step water wave preview", ""),
    (Command::ImportHeightmap, "Import heightmap", ""),
    (Command::ExportHeightmap, "Export heightmap", ""),
    (Command::SculptRaise, "Sculpt terrain raise", ""),
    (Command::SculptLower, "Sculpt terrain lower", ""),
    (Command::SculptSmooth, "Sculpt terrain smooth", ""),
    (Command::SculptFlatten, "Sculpt terrain flatten", ""),
    (Command::PaintTerrain, "Paint terrain", ""),
    (Command::PaintBase, "Paint terrain base", ""),
    (Command::PaintGrass, "Paint terrain grass", ""),
    (Command::PaintSoil, "Paint terrain soil", ""),
    (Command::PaintRock, "Paint terrain rock", ""),
    (Command::PaintVegetation, "Paint vegetation density", ""),
    (Command::EraseVegetation, "Erase vegetation density", ""),
    (
        Command::ResetVegetationDensity,
        "Reset vegetation density",
        "",
    ),
    (Command::ImportLayerImage, "Import terrain layer image", ""),
    (Command::ClearLayerImage, "Clear terrain layer image", ""),
    (Command::FewerTiles, "Decrease terrain image tiling", ""),
    (Command::MoreTiles, "Increase terrain image tiling", ""),
    (Command::DropToTerrain, "Drop selection to terrain", ""),
    (
        Command::ScatterOnTerrain,
        "Scatter selection on terrain",
        "",
    ),
    (Command::ScatterMore, "Increase scatter count", ""),
    (Command::ScatterLess, "Decrease scatter count", ""),
    (Command::ScatterWider, "Increase scatter radius", ""),
    (Command::ScatterNarrower, "Decrease scatter radius", ""),
    (
        Command::ScatterSteeper,
        "Increase scatter maximum slope",
        "",
    ),
    (
        Command::ScatterFlatter,
        "Decrease scatter maximum slope",
        "",
    ),
    (Command::ScatterMoreSpacing, "Increase scatter spacing", ""),
    (Command::ScatterLessSpacing, "Decrease scatter spacing", ""),
    (
        Command::ScatterVariationUp,
        "Increase scatter variation",
        "",
    ),
    (
        Command::ScatterVariationDown,
        "Decrease scatter variation",
        "",
    ),
    (Command::ScatterNextSeed, "Change scatter seed", ""),
    (
        Command::GenerateTerrainHills,
        "Replace terrain with hills",
        "",
    ),
    (
        Command::ErodeTerrain,
        "Erode terrain slopes",
        "Relax steep slopes with thermal erosion",
    ),
    (
        Command::ErodeConnectedTerrain,
        "Erode connected terrain",
        "Erode the connected tile region in the background",
    ),
    (
        Command::CancelTerrainErosion,
        "Cancel terrain erosion",
        "Discard the running erosion job",
    ),
    (Command::NextTerrainSeed, "Change terrain noise seed", ""),
    (
        Command::TerrainAmplitudeUp,
        "Increase terrain hill height",
        "",
    ),
    (
        Command::TerrainAmplitudeDown,
        "Decrease terrain hill height",
        "",
    ),
    (
        Command::TerrainWavelengthUp,
        "Increase terrain hill size",
        "",
    ),
    (
        Command::TerrainWavelengthDown,
        "Decrease terrain hill size",
        "",
    ),
    (Command::DrawTerrainPath, "Draw terrain path", ""),
    (Command::FinishTerrainPath, "Finish terrain path", "Enter"),
    (Command::CancelTerrainPath, "Cancel terrain path", "Esc"),
    (Command::RemovePathPoint, "Remove last path point", ""),
    (Command::WiderTerrainPath, "Widen terrain path", ""),
    (Command::NarrowerTerrainPath, "Narrow terrain path", ""),
    (Command::SculptExit, "Exit terrain sculpt", ""),
    (Command::BrushLarger, "Increase terrain brush radius", ""),
    (Command::BrushSmaller, "Decrease terrain brush radius", ""),
    (Command::Duplicate, "Duplicate hierarchy", "Ctrl+D"),
    (Command::Delete, "Delete hierarchy", "Delete"),
    (Command::Undo, "Undo", "Ctrl+Z"),
    (Command::Redo, "Redo", "Ctrl+Y"),
    (Command::Focus, "Focus selection", "F"),
    (Command::Move, "Move tool", "1"),
    (Command::Rotate, "Rotate tool", "2"),
    (Command::Scale, "Scale tool", "3"),
    (Command::ToggleSnap, "Toggle snapping", "G"),
    (Command::SetParent, "Set parent", "P"),
    (Command::NewSceneFolder, "New scene folder", ""),
    (
        Command::MoveToNewSceneFolder,
        "Move selection to new scene folder",
        "",
    ),
    (
        Command::MoveToSceneFolder,
        "Move selection to scene folder",
        "",
    ),
    (
        Command::RemoveFromSceneFolder,
        "Remove selection from scene folder",
        "",
    ),
    (Command::RenameSceneFolder, "Rename scene folder", ""),
    (Command::DeleteSceneFolder, "Delete scene folder", ""),
    (Command::ClearParent, "Clear parent", ""),
    (Command::SetParentLocal, "Set parent keep local", ""),
    (Command::ClearParentLocal, "Clear parent keep local", ""),
    (Command::ImportMesh, "Import mesh", "Ctrl+I"),
    (Command::ImportModelSections, "Import mesh sections", ""),
    (
        Command::BuildVirtualTexture(gana_core::TextureUsage::Color),
        "Build color virtual texture",
        "",
    ),
    (
        Command::BuildVirtualTexture(gana_core::TextureUsage::Normal),
        "Build normal virtual texture",
        "",
    ),
    (
        Command::BuildVirtualTexture(gana_core::TextureUsage::Data),
        "Build data virtual texture",
        "",
    ),
    (Command::GenerateLod, "Generate mesh LOD", ""),
    (Command::IncreaseLodDistance, "Increase LOD distance", ""),
    (Command::DecreaseLodDistance, "Decrease LOD distance", ""),
    (Command::RemoveLodChain, "Remove LOD chain", ""),
    (Command::ReimportSource, "Reimport source", ""),
    (Command::RelinkSource, "Relink source", ""),
    (
        Command::InspectDependencies,
        "Inspect source dependencies",
        "",
    ),
    (Command::OpenAssetFolder, "Open asset folder", ""),
    (
        Command::OpenPagedCatalog,
        "Open disk-backed asset catalog",
        "",
    ),
    (Command::ShowProjectAssets, "Show project assets", ""),
    (Command::RefreshProjectAssets, "Refresh project assets", ""),
    (
        Command::IndexProjectModel,
        "Index focused project model",
        "",
    ),
    (
        Command::InspectProjectImpact,
        "Inspect project dependency impact",
        "",
    ),
    (
        Command::InspectDependencyImpact,
        "Inspect file dependency impact",
        "",
    ),
    (
        Command::SaveDependencyIndex,
        "Export dependency snapshot",
        "",
    ),
    (
        Command::InspectDiskDependencyImpact,
        "Inspect selected source in dependency snapshot",
        "",
    ),
    (
        Command::SaveProjectRegistry,
        "Save project asset registry",
        "",
    ),
    (
        Command::SaveProjectRegistryAs,
        "Save project asset registry as",
        "",
    ),
    (
        Command::LoadProjectRegistry,
        "Load project asset registry",
        "",
    ),
    (
        Command::IndexAllProjectModels,
        "Index all project models",
        "",
    ),
    (Command::CancelProjectIndex, "Cancel project indexing", ""),
    (
        Command::StartProjectWatch,
        "Watch indexed project assets",
        "",
    ),
    (Command::StopProjectWatch, "Stop project asset watch", ""),
    (
        Command::ReviewProjectChanges,
        "Review project asset changes",
        "",
    ),
    (
        Command::DismissProjectChanges,
        "Dismiss project asset changes",
        "",
    ),
    (
        Command::ReviewAffectedSceneSources,
        "Review affected scene sources",
        "",
    ),
    (
        Command::ReimportAffectedSceneSources,
        "Reimport affected scene sources",
        "",
    ),
    (Command::CancelSceneReimport, "Cancel scene reimport", ""),
    (
        Command::ToggleAutomaticSceneReimport,
        "Toggle automatic scene reimport",
        "",
    ),
    (Command::SavePrefab, "Save selection as prefab", ""),
    (Command::PlacePrefab, "Place prefab", ""),
    (Command::SyncPrefab, "Sync prefab", ""),
    (Command::RevertPrefab, "Revert prefab overrides", ""),
    (Command::ApplyPrefab, "Apply prefab overrides to file", ""),
    (Command::TogglePrefabAutoSync, "Toggle prefab auto sync", ""),
    (Command::SceneLighting, "Scene lighting", ""),
    (Command::PostProcessing, "Edit post processing", ""),
    (
        Command::EnvironmentLighting,
        "Edit environment lighting",
        "",
    ),
    (Command::AddPointLight, "Add point light", ""),
    (Command::EditPointLights, "Edit point lights", ""),
    (Command::NextPointLight, "Next point light", ""),
    (Command::DeletePointLight, "Delete point light", ""),
    (Command::AddSpotLight, "Add spot light", ""),
    (Command::EditSpotLights, "Edit spot lights", ""),
    (Command::NextSpotLight, "Next spot light", ""),
    (Command::DeleteSpotLight, "Delete spot light", ""),
    (Command::AimSpotLight, "Aim spot light at selection", ""),
    (Command::DockLeft, "Dock panels left", ""),
    (Command::DockRight, "Dock panels right", ""),
    (Command::TogglePanels, "Toggle panels", "Ctrl+Shift+D"),
    (Command::ToggleScenePanel, "Toggle scene panel", ""),
    (Command::ToggleInspectorPanel, "Toggle inspector panel", ""),
    (Command::DockInspectorLeft, "Dock inspector left", ""),
    (Command::DockInspectorRight, "Dock inspector right", ""),
    (Command::JoinInspector, "Join inspector to scene", ""),
    (Command::FloatInspector, "Float inspector", ""),
    (Command::DetachInspector, "Detach inspector window", ""),
    (Command::ResetLayout, "Reset panel layout", ""),
];

#[derive(Default)]
pub struct Palette {
    pub query: String,
    pub selected: usize,
}

impl Palette {
    pub fn matches(&self) -> Vec<Command> {
        let query = self.query.to_ascii_lowercase();
        COMMANDS
            .iter()
            .filter(|(_, name, shortcut)| {
                let text = format!("{name} {shortcut}").to_ascii_lowercase();
                query.split_whitespace().all(|word| text.contains(word))
            })
            .map(|(command, _, _)| *command)
            .collect()
    }
    pub fn step(&mut self, direction: i32) {
        let count = self.matches().len();
        if count != 0 {
            self.selected = (self.selected as i32 + direction).rem_euclid(count as i32) as usize;
        }
    }
    pub fn input(&mut self, ch: char) {
        if ch == '\u{8}' {
            self.query.pop();
        } else if !ch.is_control() && self.query.len() < 80 {
            self.query.push(ch);
        } else {
            return;
        }
        self.selected = 0;
    }
    pub fn current(&self) -> Option<Command> {
        self.matches().get(self.selected).copied()
    }
}

pub struct PaletteLayout {
    pub x: f32,
    pub y: f32,
    pub width: f32,
}
impl PaletteLayout {
    pub const ROWS: usize = 7;
    pub fn new(view_width: f32) -> Self {
        let width = (view_width - 24.).clamp(180., 480.);
        Self {
            x: (view_width - width) * 0.5,
            y: 68.,
            width,
        }
    }
    pub fn row_y(&self, row: usize) -> f32 {
        self.y + 76. + row as f32 * 28.
    }
    pub fn page(selected: usize) -> usize {
        selected / Self::ROWS * Self::ROWS
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        if x < self.x || x >= self.x + self.width {
            return None;
        }
        (0..Self::ROWS).find(|&row| (self.row_y(row)..self.row_y(row) + 28.).contains(&y))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Move,
    Rotate,
    Scale,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    SceneFolderName(u64),
    AssetSearch,
    DetailsSearch,
    BrowserSearch,
    HeightmapOption(usize),
    Collider(usize),
    CollisionFilter(usize),
    DistanceLimit(usize, bool),
    Vegetation(usize),
    VegetationSpecies(u32, usize),
    Value(usize, usize),
    Material(usize),
    Lighting(usize),
    Environment(usize),
    ReflectionProbe(usize),
    Fog(usize),
    Weather(usize),
    PostProcessing(usize),
    Contact(usize),
    PointLight(usize),
    SpotLight(usize),
    Audio(usize),
    AudioZone(usize),
    Particle(usize),
    WaterWave(usize),
    ViewDecalSize(usize),
    DecalTint(usize),
    DecalSurface(usize),
    SceneCamera(usize),
    CameraSequence(usize),
    CinematicMarkerName,
    CinematicMarkerTime,
    CinematicDuration,
    CinematicPreviewTime,
    CinematicMarkerSelection,
    SelectedCinematicMarkerName,
    SelectedCinematicMarkerTime,
    Localization(usize),
    UiText,
    UiLocalizationKey,
    UiImageId,
    UiValue(usize),
}

#[derive(Clone, Debug)]
pub struct Edit {
    pub field: Field,
    pub text: String,
    pub replace: bool,
}
#[derive(Clone, Debug)]
pub struct Drag {
    pub point_light: Option<usize>,
    pub is_spot: bool,
    pub radius_per_pixel: Option<f32>,
    pub height_per_pixel: Option<f32>,
    pub plane_move: Option<(V3, V3, f32)>,
    pub axis: usize,
    pub start: (f32, f32),
    pub direction: (f32, f32),
    pub original: Scene,
    pub transform: Transform,
    pub parent_inverse: Affine,
    pub world_position: V3,
}

pub struct ParticlePreview {
    pub object: u64,
    pub paused: bool,
    particles: gana_runtime::SceneParticles,
}

pub struct WaterPreview {
    pub object: u64,
    pub seconds: f64,
    pub mesh: gana_core::Mesh,
    pub paused: bool,
}

pub struct CameraPlayback {
    sequence: gana_runtime::CameraSequence,
    saved: Camera,
    time: f64,
}

pub struct Editor {
    pub terrain_erosion_job: Option<crate::terrain_erosion_job::ErosionJob>,
    pub heightmap_import: Option<crate::heightmap_import::Import>,
    pub outline_selected: Option<crate::scene_outline::Item>,
    pub outline_collapsed: HashSet<crate::scene_outline::Item>,
    pub folder_move: Option<crate::scene_outline::Member>,
    pub outline_drop: Option<u64>,
    pub details: crate::details::Details,
    pub browser: crate::browser::Browser,
    pub workspace: crate::editor_chrome::Workspace,
    pub workspace_section: usize,
    pub workspace_positions: [Option<(i32, i32)>; 7],
    pub workspace_dragging: bool,
    pub workspace_dock: Option<crate::dock::Dock>,
    pub grid_visible: bool,
    pub open_menu: Option<usize>,
    pub menu_selected: Option<usize>,
    pub chrome_hover: Option<crate::editor_chrome::Hover>,
    pub window_maximized: bool,
    pub settings: crate::editor_chrome::Settings,
    pub color_picker: Option<[f32; 3]>,
    pub camera_playback: Option<CameraPlayback>,
    pub player_mode: bool,
    pub hlod_groups: Vec<gana_runtime::HlodGroup>,
    pub hlod_preview: bool,
    pub hlod_dirty: bool,
    pub hlod_bake_job: Option<crate::hlod_bake_job::BakeJob>,
    pub character_preview: Option<Box<crate::character_preview::CharacterPreview>>,
    pub navigation_preview: Option<NavigationPreview>,
    pub world_preview: Option<Box<crate::world_preview::WorldPreview>>,
    pub hidden_objects: HashSet<u64>,
    pub world_cell_size: f64,
    world_index: Option<gana_core::WorldPartition>,
    pub graph: crate::graph_editor::GraphEditor,
    pub ui: crate::ui_editor::UiEditor,
    pub localization: gana_runtime::LocalizationCatalog,
    pub localization_locale: String,
    pub localization_key: String,
    pub localization_text: String,
    pub localization_form: gana_runtime::PluralForm,
    pub physics_debug: bool,
    pub viewport_diagnostics: bool,
    pub adaptive_resolution: bool,
    pub adaptive_target: crate::adaptive_resolution::AdaptiveTarget,
    pub contact_shading: bool,
    pub contact_settings: [f32; 2],
    pub view_decal_size: [f32; 3],
    pub decal_texture: Option<gana_core::Texture>,
    pub decal_tint: [f32; 4],
    pub decal_surface: [f32; 2],
    pub decal_projector_visible: bool,
    pub frozen_decal_projector: Option<Affine>,
    pub play: Option<gana_runtime::PlaySession>,
    pub scene_particles: Option<gana_runtime::SceneParticles>,
    pub particle_preview: Option<ParticlePreview>,
    pub water_preview: Option<WaterPreview>,
    pub water_wave_index: usize,
    pub particle_instances: Vec<gana_runtime::ParticleInstance>,
    pub particle_batches: Vec<gana_runtime::ParticleBatch>,
    pub camera_preview_time: f64,
    pub camera_keys: Vec<gana_runtime::CameraKey>,
    pub camera_key_index: Option<usize>,
    pub cinematic_markers: Vec<gana_runtime::TimelineEvent>,
    pub cinematic_marker_index: Option<usize>,
    pub cinematic_duration: f64,
    cinematic_return_angles: Option<(f32, f32, f32, f32)>,
    pub camera_interpolation: gana_runtime::CameraInterpolation,
    pub play_rig: gana_runtime::CameraRig,
    pub play_tick: Option<std::time::Instant>,
    saved_camera: Option<Camera>,
    pub dock: crate::dock::Dock,
    pub scene: Scene,
    pub selected: Option<usize>,
    pub camera: Camera,
    pub mode: Mode,
    pub path: Option<PathBuf>,
    scene_bundle_root: Option<PathBuf>,
    pub dirty: bool,
    pub status: String,
    pub edit: Option<Edit>,
    pub drag: Option<Drag>,
    pub right_drag: Option<(i32, i32)>,
    pub list_scroll: usize,
    pub snap: bool,
    pub palette: Option<Palette>,
    pub parenting: Option<u64>,
    pub distance_source: Option<u64>,
    parent_keep_local: bool,
    pub asset_view: bool,
    pub asset_scroll: usize,
    pub asset_query: String,
    pub project_view: bool,
    pub project_catalog: Option<gana_assets::ProjectCatalog>,
    pub content_catalog: Option<gana_assets::ContentCatalog>,
    pub catalog_scan: Option<crate::catalog_scan::CatalogScanJob>,
    pub dependency_job: Option<crate::dependency_job::DependencyJob>,
    pub virtual_texture_job: Option<crate::virtual_texture_job::VirtualTextureJob>,
    pub paged_catalog: Option<crate::paged_browser::PagedBrowser>,
    pub content_focus: Option<usize>,
    pub project_registry: crate::project_registry::ProjectRegistry,
    pub scene_reimport: Option<crate::scene_reimport::ReimportJob>,
    pub automatic_scene_reimport: bool,
    pub scene_reimport_automatic: bool,
    pub prefab_auto_sync: bool,
    pub particle_page: Option<usize>,
    pub audio_view: bool,
    pub water_view: bool,
    pub material_view: bool,
    pub lighting_view: bool,
    pub environment_view: bool,
    pub fog_view: bool,
    pub weather_view: bool,
    pub weather_key: usize,
    pub post_view: bool,
    pub point_light_index: Option<usize>,
    pub spot_light_index: Option<usize>,
    pub spot_cone_page: bool,
    pub terrain_brush: Option<gana_core::Brush>,
    pub terrain_paint: Option<usize>,
    pub vegetation_paint: Option<bool>,
    pub terrain_hover: Option<[f32; 3]>,
    pub scatter_count: usize,
    pub scatter_radius: f32,
    pub scatter_slope: f32,
    pub scatter_spacing: f32,
    pub scatter_variation: f32,
    pub scatter_seed: u64,
    pub terrain_seed: u64,
    pub terrain_amplitude: f32,
    pub terrain_wavelength: f32,
    pub terrain_path: Option<TerrainPath>,
    pub path_half_width: f32,
    undo: Vec<EditSnapshot>,
    redo: Vec<EditSnapshot>,
}

struct EditSnapshot {
    scene: Scene,
    hlod_groups: Vec<gana_runtime::HlodGroup>,
}

pub struct NavigationPreview {
    pub object: u64,
    pub mesh: u64,
    pub navigation: gana_runtime::NavMesh,
}

pub struct TerrainPath {
    pub object: u64,
    pub points: Vec<[f32; 3]>,
}

impl Default for Editor {
    fn default() -> Self {
        let mut e = Self {
            terrain_erosion_job: None,
            heightmap_import: None,
            outline_selected: None,
            outline_collapsed: HashSet::new(),
            folder_move: None,
            outline_drop: None,
            details: Default::default(),
            browser: Default::default(),
            workspace: Default::default(),
            workspace_section: 0,
            workspace_positions: [
                None,
                Some((16, 8)),
                Some((16, 8)),
                Some((16, 8)),
                Some((16, 8)),
                None,
                Some((16, 8)),
            ],
            workspace_dragging: false,
            workspace_dock: None,
            grid_visible: true,
            open_menu: None,
            menu_selected: None,
            chrome_hover: None,
            window_maximized: false,
            settings: Default::default(),
            color_picker: None,
            player_mode: false,
            hlod_groups: Vec::new(),
            hlod_preview: false,
            hlod_dirty: false,
            hlod_bake_job: None,
            character_preview: None,
            navigation_preview: None,
            world_preview: None,
            hidden_objects: HashSet::new(),
            world_cell_size: 128.,
            world_index: None,
            graph: Default::default(),
            ui: Default::default(),
            localization: gana_runtime::LocalizationCatalog::new("en")
                .expect("valid default locale"),
            localization_locale: "en".into(),
            localization_key: String::new(),
            localization_text: String::new(),
            localization_form: gana_runtime::PluralForm::Other,
            physics_debug: false,
            viewport_diagnostics: false,
            adaptive_resolution: false,
            adaptive_target: Default::default(),
            contact_shading: false,
            contact_settings: [0.65, 1.0],
            view_decal_size: [1., 1., 0.5],
            decal_texture: None,
            decal_tint: [0.12, 0.12, 0.12, 1.],
            decal_surface: [0.002, 0.25],
            decal_projector_visible: false,
            frozen_decal_projector: None,
            play: None,
            scene_particles: None,
            particle_preview: None,
            water_preview: None,
            water_wave_index: 0,
            particle_instances: Vec::new(),
            particle_batches: Vec::new(),
            camera_playback: None,
            camera_preview_time: 0.,
            camera_keys: Vec::new(),
            camera_key_index: None,
            cinematic_markers: Vec::new(),
            cinematic_marker_index: None,
            cinematic_duration: 0.,
            cinematic_return_angles: None,
            camera_interpolation: gana_runtime::CameraInterpolation::Linear,
            play_rig: Default::default(),
            play_tick: None,
            saved_camera: None,
            dock: crate::dock::Dock::default(),
            scene: Scene::default(),
            selected: None,
            camera: Camera::default(),
            mode: Mode::Move,
            path: None,
            scene_bundle_root: None,
            dirty: false,
            status: "Ready".into(),
            edit: None,
            drag: None,
            right_drag: None,
            list_scroll: 0,
            snap: false,
            palette: None,
            parenting: None,
            distance_source: None,
            parent_keep_local: false,
            asset_view: false,
            asset_scroll: 0,
            asset_query: String::new(),
            project_view: false,
            project_catalog: None,
            content_catalog: None,
            catalog_scan: None,
            dependency_job: None,
            virtual_texture_job: None,
            paged_catalog: None,
            content_focus: None,
            project_registry: Default::default(),
            scene_reimport: None,
            automatic_scene_reimport: false,
            scene_reimport_automatic: false,
            prefab_auto_sync: true,
            particle_page: None,
            audio_view: false,
            water_view: false,
            material_view: false,
            lighting_view: false,
            environment_view: false,
            fog_view: false,
            weather_view: false,
            weather_key: 0,
            post_view: false,
            point_light_index: None,
            spot_light_index: None,
            spot_cone_page: false,
            terrain_brush: None,
            terrain_paint: None,
            vegetation_paint: None,
            terrain_hover: None,
            scatter_count: 24,
            scatter_radius: 8.,
            scatter_slope: 90.,
            scatter_spacing: 0.,
            scatter_variation: 0.,
            scatter_seed: 0,
            terrain_seed: 0,
            terrain_amplitude: 8.,
            terrain_wavelength: 32.,
            terrain_path: None,
            path_half_width: 2.,
            undo: Vec::new(),
            redo: Vec::new(),
        };
        e.scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Cube".into(),
            transform: Transform {
                position: [0., 0.5, 0.],
                ..Transform::default()
            },
        });
        e.selected = Some(0);
        e
    }
}

impl Editor {
    pub fn audio_root(&self) -> Option<&Path> {
        self.path.as_deref().map(|path| {
            if path.is_dir() {
                path
            } else {
                path.parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new("."))
            }
        })
    }
    /// Search bundle products before the open project content folder.
    pub fn virtual_texture_roots(&self) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        if let Some(path) = &self.scene_bundle_root {
            roots.push(path.clone());
        }
        if let Some(parent) = self
            .path
            .as_deref()
            .filter(|path| !path.is_dir())
            .and_then(|path| path.parent())
        {
            let parent = if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            };
            if !roots.iter().any(|root| root == parent) {
                roots.push(parent.to_owned());
            }
        }
        if let Some(catalog) = &self.project_catalog {
            if !roots.contains(&catalog.root) {
                roots.push(catalog.root.clone());
            }
        }
        roots
    }

    pub fn set_scene_path(&mut self, path: Option<PathBuf>) {
        self.scene_bundle_root = path.as_ref().filter(|path| path.is_dir()).cloned();
        self.path = path;
    }
    /// Scene used for world rendering. Play owns its mutable simulation snapshot.
    pub fn render_scene(&self) -> &gana_core::Scene {
        self.play.as_ref().map_or(&self.scene, |play| play.scene())
    }

    pub fn preview_weather(&self) -> Option<gana_core::Weather> {
        if self.weather_view
            && self.environment_view
            && self.play.is_none()
            && self.scene.weather.is_some()
        {
            Some(self.current_weather_key().weather)
        } else {
            None
        }
    }

    pub fn preview_lighting(&self) -> gana_core::SceneLighting {
        let light = self.render_scene().lighting;
        self.preview_weather()
            .map_or(light, |weather| weather.apply_lighting(light))
    }

    pub fn attach_navigation(&mut self, navigation: gana_runtime::NavMesh) -> Result<(), String> {
        let object = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .ok_or("Select a terrain object")?;
        let mesh = object
            .mesh
            .filter(|&id| self.scene.terrain(id).is_some())
            .ok_or("Select a terrain object")?;
        self.navigation_preview = Some(NavigationPreview {
            object: object.id,
            mesh,
            navigation,
        });
        self.status = "Navigation preview loaded".into();
        Ok(())
    }

    pub fn build_terrain_navigation(&mut self) {
        let result = (|| -> Result<NavigationPreview, String> {
            let object = self
                .selected
                .and_then(|i| self.scene.objects.get(i))
                .ok_or("Select a terrain object")?;
            let mesh = object.mesh.ok_or("Select a terrain object")?;
            let field = self.scene.terrain(mesh).ok_or("Select a terrain object")?;
            let navigation = gana_runtime::NavMesh::from_heightfield(
                field,
                gana_runtime::NavBuildSettings::default(),
                &Default::default(),
            )?;
            Ok(NavigationPreview {
                object: object.id,
                mesh,
                navigation,
            })
        })();
        match result {
            Ok(preview) => {
                self.status = format!(
                    "Navigation preview | {} polygons",
                    preview.navigation.polygons().count()
                );
                self.navigation_preview = Some(preview);
            }
            Err(error) => self.status = error,
        }
    }

    pub fn clear_navigation_preview(&mut self) {
        self.navigation_preview = None;
        self.status = "Navigation preview cleared".into();
    }

    pub fn toggle_contact_shading(&mut self) {
        self.contact_shading = !self.contact_shading;
        self.status = if self.contact_shading {
            "Viewport contact shading on"
        } else {
            "Viewport contact shading off"
        }
        .into();
    }

    pub fn set_contact_setting(&mut self, index: usize, value: f32) -> Result<(), String> {
        let range = match index {
            0 => 0.1..=2.0,
            1 => 0.0..=2.0,
            _ => return Err("Invalid contact shading field".into()),
        };
        if !value.is_finite() || !range.contains(&value) {
            return Err("Contact shading value is outside its range".into());
        }
        self.contact_settings[index] = value;
        self.status = "Viewport contact shading updated".into();
        Ok(())
    }

    pub fn toggle_viewport_diagnostics(&mut self) {
        self.viewport_diagnostics = !self.viewport_diagnostics;
        self.status = if self.viewport_diagnostics {
            "Viewport diagnostics on"
        } else {
            "Viewport diagnostics off"
        }
        .into();
    }

    pub fn toggle_adaptive_resolution(&mut self) {
        self.adaptive_resolution = !self.adaptive_resolution;
        self.status = if self.adaptive_resolution {
            "Adaptive viewport resolution on"
        } else {
            "Adaptive viewport resolution off"
        }
        .into();
    }

    pub fn cycle_adaptive_target(&mut self) {
        self.adaptive_target = self.adaptive_target.next();
        self.status = format!(
            "Adaptive resolution target {} FPS",
            self.adaptive_target.fps()
        );
    }
    pub fn toggle_physics_debug(&mut self) {
        self.physics_debug = !self.physics_debug;
        self.status = if self.physics_debug {
            "Physics debug on"
        } else {
            "Physics debug off"
        }
        .into();
    }

    /// Reuse the export index across edits, rebuilding when the cell size changes.
    pub fn refresh_world_index(&mut self) -> Result<&gana_core::WorldPartition, String> {
        if self
            .world_index
            .as_ref()
            .is_some_and(|index| index.cell_size() == self.world_cell_size)
        {
            self.world_index
                .as_mut()
                .unwrap()
                .refresh_from_scene(&self.scene)?;
        } else {
            self.world_index = Some(gana_core::WorldPartition::from_scene_cached(
                &self.scene,
                self.world_cell_size,
            )?);
        }
        Ok(self.world_index.as_ref().unwrap())
    }

    pub fn resize_world_cells(&mut self, larger: bool) {
        let scale = if larger { 2. } else { 0.5 };
        self.world_cell_size = (self.world_cell_size * scale).clamp(16., 4096.);
        self.status = format!("World cell size: {} units", self.world_cell_size);
    }

    pub fn preview_ui_localization(&mut self) -> Result<usize, String> {
        let missing = self
            .ui
            .preview_localization(&self.localization, &self.localization_locale)?;
        self.ui.active = true;
        self.graph.active = false;
        Ok(missing)
    }

    pub fn localization_command(&mut self, command: Command) -> Result<String, String> {
        use gana_runtime::{PluralForm as F, PluralRule as R};
        match command {
            Command::CycleLocalizationForm => {
                self.localization_form = match self.localization_form {
                    F::Other => F::Zero,
                    F::Zero => F::One,
                    F::One => F::Two,
                    F::Two => F::Few,
                    F::Few => F::Many,
                    F::Many => F::Other,
                };
                Ok(format!("Plural form | {:?}", self.localization_form))
            }
            Command::CycleLocalizationRule => {
                let rule = match self
                    .localization
                    .rule(&self.localization_locale)?
                    .unwrap_or(R::Other)
                {
                    R::Other => R::English,
                    R::English => R::Hindi,
                    R::Hindi => R::Slavic,
                    R::Slavic => R::Arabic,
                    R::Arabic => R::Other,
                };
                self.localization
                    .set_rule(&self.localization_locale, rule)?;
                Ok(format!("Plural rule | {:?}", rule))
            }
            Command::SetLocalizationEntry => {
                self.localization.insert(
                    &self.localization_locale,
                    &self.localization_key,
                    self.localization_form,
                    self.localization_text.clone(),
                )?;
                Ok("Localization entry set".into())
            }
            Command::LoadLocalizationEntry => {
                self.localization_text = self
                    .localization
                    .entry(
                        &self.localization_locale,
                        &self.localization_key,
                        self.localization_form,
                    )?
                    .ok_or("Localization entry not found")?
                    .to_string();
                Ok("Localization entry loaded".into())
            }
            Command::RemoveLocalizationEntry => {
                let removed = self.localization.remove(
                    &self.localization_locale,
                    &self.localization_key,
                    self.localization_form,
                )?;
                Ok(if removed {
                    "Localization entry removed"
                } else {
                    "Localization entry not found"
                }
                .into())
            }
            _ => Err("Unknown localization command".into()),
        }
    }

    pub fn bind_localization(&mut self) -> Result<(), String> {
        let text = self.localization.encode()?;
        if self.scene.localization_catalog.as_ref() != Some(&text) {
            self.checkpoint();
            self.scene.localization_catalog = Some(text);
        }
        Ok(())
    }

    pub fn edit_scene_localization(&mut self) -> Result<(), String> {
        let text = self
            .scene
            .localization_catalog
            .as_deref()
            .ok_or("Scene has no localization catalog")?;
        self.localization = gana_runtime::LocalizationCatalog::decode(text)?;
        Ok(())
    }

    pub fn remove_scene_localization(&mut self) {
        if self.scene.localization_catalog.is_some() {
            self.checkpoint();
            self.scene.localization_catalog = None;
        }
    }

    pub fn bind_ui(&mut self) -> Result<(), String> {
        let text = self.ui.document.encode()?;
        if self.scene.visual_ui.as_ref() != Some(&text) {
            self.checkpoint();
            self.scene.visual_ui = Some(text);
        }
        Ok(())
    }

    pub fn edit_scene_ui(&mut self) -> Result<(), String> {
        let text = self
            .scene
            .visual_ui
            .as_deref()
            .ok_or("Scene has no UI document")?;
        let document = gana_runtime::UiDocument::decode(text)?;
        self.ui = crate::ui_editor::UiEditor::from_document(document)?;
        Ok(())
    }

    pub fn unbind_ui(&mut self) {
        if self.scene.visual_ui.is_some() {
            self.checkpoint();
            self.scene.visual_ui = None;
        }
    }

    pub fn bind_graph(&mut self) -> Result<(), String> {
        let text = self.graph.encode()?;
        if self.scene.visual_graph.as_ref() != Some(&text) {
            self.checkpoint();
            self.scene.visual_graph = Some(text);
        }
        Ok(())
    }

    pub fn edit_scene_graph(&mut self) -> Result<(), String> {
        let text = self
            .scene
            .visual_graph
            .as_deref()
            .ok_or("Scene has no graph")?;
        self.graph = crate::graph_editor::GraphEditor::decode(text)?;
        Ok(())
    }

    pub fn unbind_graph(&mut self) {
        if self.scene.visual_graph.is_some() {
            self.checkpoint();
            self.scene.visual_graph = None;
        }
    }

    pub fn start_play(&mut self) {
        self.stop_camera_playback();
        self.water_preview = None;
        if self.play.is_some() {
            return;
        }
        self.stop_particle_preview();
        let result = (|| -> Result<(gana_runtime::PlaySession, Option<gana_runtime::SceneParticles>), String> {
            if self.hlod_preview {
                gana_runtime::HlodTree::new(&self.scene, &self.hlod_groups)?;
            }
            let world = self.scene.world_transforms()?;
            let terrain =
                self.scene.objects.iter().enumerate().find_map(|(i, o)| {
                    o.mesh.and_then(|id| self.scene.terrain(id)).map(|f| (i, f))
                });
            let spawn = if let Some(start) = self.scene.player_start {
                start.validate()?;
                start.position
            } else if let Some((index, field)) = terrain {
                let height = field.surface_at(0., 0.).ok_or("Invalid terrain center")?.0;
                let mut point = world[index].point([0., height, 0.]);
                point[1] += 0.05;
                point
            } else {
                let mut point = self
                    .selected
                    .and_then(|i| world.get(i))
                    .map_or([0.; 3], |w| w.translation);
                point[1] += 2.;
                point
            };
            let mut play = gana_runtime::PlaySession::new_with_colliders(
                &self.scene,
                spawn,
                &self.scene.box_colliders,
            )?;
            use gana_runtime::Action;
            for (key, action) in [
                (65, Action::Left),
                (68, Action::Right),
                (87, Action::Forward),
                (83, Action::Back),
                (32, Action::Jump),
                (69, Action::Interact),
            ] {
                play.input().bind(key, action);
            }
            let (yaw, pitch) = self
                .scene
                .player_start
                .map_or((self.camera.yaw, self.camera.pitch), |s| (s.yaw, s.pitch));
            play.set_view_direction(yaw, pitch)?;
            let particles = if self.scene.particle_emitters.is_empty() {
                None
            } else {
                Some(gana_runtime::SceneParticles::new(&self.scene)?)
            };
            Ok((play, particles))
        })();
        match result {
            Ok((play, particles)) => {
                self.graph.active = false;
                self.ui.active = false;
                self.saved_camera = Some(self.camera);
                self.camera.roll = 0.;
                self.camera.vertical_fov = crate::math::Frustum::FOV;
                if let Some(start) = self.scene.player_start {
                    self.camera.yaw = start.yaw;
                    self.camera.pitch = start.pitch;
                }
                self.play = Some(play);
                self.scene_particles = particles;
                self.particle_instances.clear();
                self.particle_batches.clear();
                self.play_tick = Some(std::time::Instant::now());
                self.update_play_camera();
                self.status =
                    "Playing. WASD move, Space jump, right-drag look, P pause, Esc stop".into();
            }
            Err(error) => self.status = error,
        }
    }

    pub fn edit_audio_zone(&mut self, factor: Option<f32>) {
        let Some(id) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .map(|o| o.id)
        else {
            self.status = "Select an audio zone object first".into();
            return;
        };
        let mut next = self.scene.clone();
        let index = next.audio_zones.iter().position(|z| z.object == id);
        match (index, factor) {
            (Some(i), Some(factor)) => {
                next.audio_zones[i].inner_radius *= factor;
                next.audio_zones[i].outer_radius *= factor;
            }
            (Some(i), None) => {
                next.audio_zones.remove(i);
            }
            (None, None) => next.audio_zones.push(gana_core::SceneAudioZone {
                object: id,
                inner_radius: 2.,
                outer_radius: 10.,
                wet: 0.6,
                feedback: 0.35,
            }),
            (None, Some(_)) => {
                self.status = "Selected object has no audio zone".into();
                return;
            }
        }
        if let Err(error) = next.validate_audio() {
            self.status = error;
            return;
        }
        self.checkpoint();
        self.scene = next;
        self.status = "Audio zone updated".into();
    }

    pub fn attach_audio(&mut self, clip: gana_core::AudioClip) -> Result<(), String> {
        let object = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .ok_or("Select an object first")?
            .id;
        let existing = self
            .scene
            .audio_emitters
            .iter()
            .position(|e| e.object == object);
        let id = self
            .scene
            .audio_clips
            .iter()
            .map(|c| c.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or("Audio clip IDs exhausted")?;
        let mut next = self.scene.clone();
        if let Some(index) = existing {
            next.audio_emitters[index].clip = id;
        } else {
            next.audio_emitters.push(gana_core::AudioEmitter {
                object,
                clip: id,
                ..Default::default()
            });
        }
        next.audio_clips
            .push(gana_core::SceneAudioClip { id, clip });
        Self::prune_audio(&mut next);
        next.validate_audio()?;
        self.checkpoint();
        self.scene = next;
        self.status = "Audio attached".into();
        Ok(())
    }

    pub fn attach_audio_file(&mut self, path: &Path) -> Result<(), String> {
        if path.extension().is_some_and(|ext| {
            ["wav", "ogg", "oga"]
                .iter()
                .any(|s| ext.eq_ignore_ascii_case(s))
        }) {
            if self.selected.is_none() {
                return Err("Select an object first".into());
            }
            let root = self
                .audio_root()
                .ok_or("Save the scene before attaching streamed audio")?;
            let reference = gana_assets::stage_scene_audio_stream(path, root)?;
            self.attach_audio(gana_core::AudioClip::from_stream(reference)?)
        } else {
            self.attach_audio(gana_assets::import_audio(path)?)
        }
    }

    fn prune_audio(scene: &mut Scene) {
        let used: HashSet<_> = scene.audio_emitters.iter().map(|e| e.clip).collect();
        scene.audio_clips.retain(|c| used.contains(&c.id));
    }

    pub fn selected_audio_index(&self) -> Option<usize> {
        let object = self.selected.and_then(|i| self.scene.objects.get(i))?.id;
        self.scene
            .audio_emitters
            .iter()
            .position(|e| e.object == object)
    }

    pub fn selected_zone_index(&self) -> Option<usize> {
        let object = self.selected.and_then(|i| self.scene.objects.get(i))?.id;
        self.scene
            .audio_zones
            .iter()
            .position(|z| z.object == object)
    }

    /// Assign the next clip to the selected object, preserving emitter settings.
    pub fn selected_particle_index(&self) -> Option<usize> {
        let id = self.selected.and_then(|i| self.scene.objects.get(i))?.id;
        self.scene
            .particle_emitters
            .iter()
            .position(|e| e.object == id)
    }

    pub fn show_particle_inspector(&mut self) {
        if self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .is_none()
        {
            self.status = "Select an object first".into();
            return;
        }
        self.lighting_view = false;
        self.material_view = false;
        self.audio_view = false;
        self.water_view = false;
        self.particle_page = Some(0);
        self.status = "Particle inspector".into();
    }

    pub fn toggle_particle_emitter(&mut self) {
        let Some(id) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .map(|o| o.id)
        else {
            self.status = "Select an object first".into();
            return;
        };
        if let Some(index) = self.selected_particle_index() {
            self.checkpoint();
            self.scene.particle_emitters.remove(index);
            self.status = "Particle emitter removed".into();
            return;
        }
        let settings = gana_core::ParticleSettings::default();
        self.checkpoint();
        self.scene
            .particle_emitters
            .push(gana_core::SceneParticleEmitter {
                object: id,
                seed: 1,
                autostart: true,
                settings,
            });
        self.status = "Particle emitter added".into();
    }

    /// Preview only the selected emitter without changing the authored scene.
    pub fn toggle_particle_preview(&mut self) {
        if let Some(preview) = &self.particle_preview {
            let selected = self
                .selected_particle_index()
                .map(|i| self.scene.particle_emitters[i].object);
            let same_or_missing = selected.is_none_or(|id| id == preview.object);
            self.stop_particle_preview();
            if same_or_missing {
                self.status = "Particle preview stopped".into();
                return;
            }
        }
        if self.play.is_some() {
            self.status = "Stop Play before previewing particles".into();
            return;
        }
        let Some(index) = self.selected_particle_index() else {
            self.status = "Select an object with particles first".into();
            return;
        };
        let object = self.scene.particle_emitters[index].object;
        match gana_runtime::SceneParticles::for_object(&self.scene, object, true) {
            Ok(preview) => {
                self.particle_preview = Some(ParticlePreview {
                    object,
                    paused: false,
                    particles: preview,
                });
                self.status = "Particle preview running".into();
            }
            Err(error) => self.status = error,
        }
    }

    fn ensure_selected_particle_preview(&mut self) -> Option<u64> {
        let Some(index) = self.selected_particle_index() else {
            self.status = "Select an object with particles first".into();
            return None;
        };
        let id = self.scene.particle_emitters[index].object;
        if self
            .particle_preview
            .as_ref()
            .is_some_and(|preview| preview.object != id)
        {
            self.stop_particle_preview();
        }
        if self.particle_preview.is_none() {
            self.toggle_particle_preview();
        }
        self.particle_preview.as_ref().map(|preview| preview.object)
    }

    pub fn restart_particle_preview(&mut self) {
        let Some(id) = self.ensure_selected_particle_preview() else {
            return;
        };
        match self
            .particle_preview
            .as_mut()
            .unwrap()
            .particles
            .restart(id)
        {
            Ok(()) => {
                self.particle_preview
                    .as_ref()
                    .unwrap()
                    .particles
                    .instances_with_bounds(
                        &mut self.particle_instances,
                        &mut self.particle_batches,
                    );
                self.status = "Particle preview restarted".into();
            }
            Err(error) => self.status = error,
        }
    }

    pub fn burst_particle_preview(&mut self) {
        let Some(id) = self.ensure_selected_particle_preview() else {
            return;
        };
        match self
            .particle_preview
            .as_mut()
            .unwrap()
            .particles
            .burst(id, 32)
        {
            Ok(count) => {
                self.particle_preview
                    .as_ref()
                    .unwrap()
                    .particles
                    .instances_with_bounds(
                        &mut self.particle_instances,
                        &mut self.particle_batches,
                    );
                self.status = format!("Particle preview burst: {count}");
            }
            Err(error) => self.status = error,
        }
    }

    fn stop_particle_preview(&mut self) {
        if self.particle_preview.take().is_some() {
            self.particle_instances.clear();
            self.particle_batches.clear();
        }
    }

    fn selected_preview_is_active(&self) -> bool {
        let selected = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .map(|o| o.id);
        self.particle_preview
            .as_ref()
            .is_some_and(|p| Some(p.object) == selected)
    }

    pub fn toggle_particle_preview_pause(&mut self) {
        if !self.selected_preview_is_active() {
            self.status = "Start a preview for the selected emitter first".into();
            return;
        }
        let Some(preview) = &mut self.particle_preview else {
            self.status = "Start a particle preview first".into();
            return;
        };
        preview.paused = !preview.paused;
        self.status = if preview.paused {
            "Particle preview paused"
        } else {
            "Particle preview resumed"
        }
        .into();
    }

    pub fn step_particle_preview(&mut self) {
        if !self.selected_preview_is_active()
            || !self
                .particle_preview
                .as_ref()
                .is_some_and(|preview| preview.paused)
        {
            self.status = "Pause the particle preview before stepping".into();
            return;
        }
        self.advance_particle_preview_inner(1. / 60.);
        if self.particle_preview.is_some() {
            self.status = "Particle preview stepped".into();
        }
    }

    pub fn advance_particle_preview(&mut self, seconds: f64) {
        if self
            .particle_preview
            .as_ref()
            .is_some_and(|preview| !preview.paused)
        {
            self.advance_particle_preview_inner(seconds);
        }
    }

    fn advance_particle_preview_inner(&mut self, seconds: f64) {
        if let Some(preview) = &mut self.particle_preview {
            match preview.particles.advance(&self.scene, seconds) {
                Ok(_) => preview.particles.instances_with_bounds(
                    &mut self.particle_instances,
                    &mut self.particle_batches,
                ),
                Err(error) => {
                    self.stop_particle_preview();
                    self.status = format!("Particle preview failed: {error}");
                }
            }
        }
    }

    pub fn set_particle_sprite_texture(&mut self, texture: gana_core::Texture) {
        let Some(index) = self.selected_particle_index() else {
            self.status = "Select an object with particles first".into();
            return;
        };
        if texture.width() > 256 || texture.height() > 256 {
            self.status = "Particle sprite must be at most 256 by 256 pixels".into();
            return;
        }
        self.checkpoint();
        self.scene.particle_emitters[index].settings.sprite_texture = Some(texture);
        self.status = "Custom particle sprite assigned".into();
    }

    pub fn clear_particle_sprite_texture(&mut self) {
        let Some(index) = self.selected_particle_index() else {
            self.status = "Select an object with particles first".into();
            return;
        };
        if self.scene.particle_emitters[index]
            .settings
            .sprite_texture
            .is_some()
        {
            self.checkpoint();
            self.scene.particle_emitters[index].settings.sprite_texture = None;
        }
        self.status = "Procedural particle sprite restored".into();
    }

    pub fn toggle_particle_sprite(&mut self) {
        let Some(index) = self.selected_particle_index() else {
            self.status = "Select an object with particles first".into();
            return;
        };
        self.checkpoint();
        self.scene.particle_emitters[index].settings.sprite_texture = None;
        let sprite = &mut self.scene.particle_emitters[index].settings.sprite;
        *sprite = match *sprite {
            gana_core::ParticleSprite::Square => gana_core::ParticleSprite::Soft,
            gana_core::ParticleSprite::Soft => gana_core::ParticleSprite::Square,
        };
        self.status = format!("Particle sprite {:?}", sprite);
    }

    pub fn toggle_particle_autostart(&mut self) {
        let Some(index) = self.selected_particle_index() else {
            self.status = "Select an object with particles first".into();
            return;
        };
        self.checkpoint();
        let emitter = &mut self.scene.particle_emitters[index];
        emitter.autostart = !emitter.autostart;
        self.status = format!(
            "Particle autostart {}",
            if emitter.autostart { "on" } else { "off" }
        );
    }

    pub fn next_embedded_audio(&mut self) {
        let Some(object) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .map(|o| o.id)
        else {
            self.status = "Select an object first".into();
            return;
        };
        let clips = &self.scene.audio_clips;
        if clips.is_empty() {
            self.status = "No audio clips".into();
            return;
        }
        let existing = self.selected_audio_index();
        let current = existing.and_then(|i| {
            clips
                .iter()
                .position(|c| c.id == self.scene.audio_emitters[i].clip)
        });
        let id = clips[current.map_or(0, |i| (i + 1) % clips.len())].id;
        if existing.is_some_and(|i| self.scene.audio_emitters[i].clip == id) {
            self.status = "No other audio clip".into();
            return;
        }
        self.checkpoint();
        if let Some(i) = existing {
            self.scene.audio_emitters[i].clip = id;
        } else {
            self.scene.audio_emitters.push(gana_core::AudioEmitter {
                object,
                clip: id,
                ..Default::default()
            });
        }
        Self::prune_audio(&mut self.scene);
        self.status = format!("Using audio clip {id}");
    }

    pub fn selected_audio_clip(&self) -> Option<(&gana_core::AudioClip, &gana_core::AudioEmitter)> {
        let emitter = &self.scene.audio_emitters[self.selected_audio_index()?];
        let clip = &self
            .scene
            .audio_clips
            .iter()
            .find(|c| c.id == emitter.clip)?
            .clip;
        Some((clip, emitter))
    }

    pub fn show_audio_inspector(&mut self) {
        if self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .is_none()
        {
            self.status = "Select an object first".into();
            return;
        }
        self.lighting_view = false;
        self.material_view = false;
        self.particle_page = None;
        self.water_view = false;
        self.audio_view = true;
        self.status = "Audio inspector".into();
    }

    pub fn cycle_audio_bus(&mut self) {
        let Some(index) = self.selected_audio_index() else {
            self.status = "Select an object with audio first".into();
            return;
        };
        self.checkpoint();
        let emitter = &mut self.scene.audio_emitters[index];
        emitter.bus = match emitter.bus {
            gana_core::SceneAudioBus::Effects => gana_core::SceneAudioBus::Music,
            gana_core::SceneAudioBus::Music => gana_core::SceneAudioBus::Voice,
            gana_core::SceneAudioBus::Voice => gana_core::SceneAudioBus::Effects,
        };
        self.status = format!("Audio bus {:?}", emitter.bus);
    }

    pub fn edit_audio(&mut self, action: u8) {
        let Some(object) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .map(|o| o.id)
        else {
            self.status = "Select an object first".into();
            return;
        };
        let Some(index) = self
            .scene
            .audio_emitters
            .iter()
            .position(|e| e.object == object)
        else {
            self.status = "Selected object has no audio".into();
            return;
        };
        self.checkpoint();
        let emitter = &mut self.scene.audio_emitters[index];
        match action {
            0 => {
                emitter.start = match emitter.start {
                    gana_core::AudioStart::SceneStart => gana_core::AudioStart::Interact,
                    gana_core::AudioStart::Interact => gana_core::AudioStart::SceneStart,
                }
            }
            1 => emitter.looping = !emitter.looping,
            2 => emitter.spatial = !emitter.spatial,
            _ => {
                self.scene.audio_emitters.remove(index);
                Self::prune_audio(&mut self.scene);
            }
        }
        self.status = "Audio settings updated".into();
    }

    pub fn toggle_player_hud(&mut self, prompt: bool) {
        self.checkpoint();
        let enabled = if prompt {
            self.scene.player_hud.interaction_prompt = !self.scene.player_hud.interaction_prompt;
            self.scene.player_hud.interaction_prompt
        } else {
            self.scene.player_hud.crosshair = !self.scene.player_hud.crosshair;
            self.scene.player_hud.crosshair
        };
        self.status = format!(
            "{} {}",
            if prompt {
                "Interaction prompt"
            } else {
                "Crosshair"
            },
            if enabled { "on" } else { "off" }
        );
    }

    pub fn set_player_start(&mut self, clear: bool) {
        let start = if clear {
            None
        } else {
            let mut position = self.camera.position.array();
            position[1] -= self.play_rig.eye_height;
            let start = gana_core::PlayerStart {
                position,
                yaw: self.camera.yaw,
                pitch: self.camera.pitch,
            };
            if let Err(error) = start.validate() {
                self.status = error;
                return;
            }
            Some(start)
        };
        if self.scene.player_start != start {
            self.checkpoint();
            self.scene.player_start = start;
        }
        self.status = if clear {
            "Player start cleared"
        } else {
            "Player start set from view"
        }
        .into();
    }

    pub fn capture_camera_key(&mut self) {
        use gana_runtime::{CameraKey, CameraSequence};
        let rotation = self.camera.rotation();
        let result = rotation.and_then(|rotation| {
            if self.camera_keys.len() >= 100_000 {
                return Err("Too many camera keys".into());
            }
            let time = self.camera_keys.last().map_or(0., |key| key.time + 1.);
            let key = CameraKey {
                time,
                position: self.camera.position.array(),
                rotation,
                vertical_fov: self.camera.vertical_fov,
            };
            let mut validation = Vec::new();
            if let Some(previous) = self.camera_keys.last() {
                validation.push(*previous);
            }
            validation.push(key);
            CameraSequence::new(validation, self.camera_interpolation)?;
            Ok(key)
        });
        match result {
            Ok(key) => {
                self.camera_keys.push(key);
                self.camera_key_index = Some(self.camera_keys.len() - 1);
                self.status = format!("Camera key captured | {:.1}s", key.time);
            }
            Err(error) => self.status = error,
        }
    }

    pub fn toggle_camera_playback(&mut self) {
        if self.camera_playback.is_some() {
            self.stop_camera_playback();
            return;
        }
        if self.play.is_some() {
            self.status = "Stop Play before previewing a camera sequence".into();
            return;
        }
        let result =
            gana_runtime::CameraSequence::new(self.camera_keys.clone(), self.camera_interpolation);
        match result {
            Ok(sequence) if sequence.duration() > 0. => {
                let saved = self.camera;
                self.camera_playback = Some(CameraPlayback {
                    sequence,
                    saved,
                    time: 0.,
                });
                self.advance_camera_playback(0.);
                self.status = "Camera sequence playing".into();
            }
            Ok(_) => self.status = "Camera sequence needs a positive duration".into(),
            Err(error) => self.status = error,
        }
    }

    pub fn stop_camera_playback(&mut self) {
        if let Some(playback) = self.camera_playback.take() {
            self.camera = playback.saved;
            self.status = "Camera sequence playback stopped".into();
        }
    }

    pub fn advance_camera_playback(&mut self, seconds: f64) {
        if !seconds.is_finite() || seconds < 0. {
            return;
        }
        let Some(playback) = &mut self.camera_playback else {
            return;
        };
        playback.time += seconds;
        if playback.time >= playback.sequence.duration() {
            self.stop_camera_playback();
            return;
        }
        match playback.sequence.sample(playback.time) {
            Ok(pose) => {
                self.camera.apply_cinematic_pose(pose);
                self.camera_preview_time = playback.time;
            }
            Err(error) => {
                self.stop_camera_playback();
                self.status = error;
            }
        }
    }

    pub fn remove_selected_camera_key(&mut self) {
        let Some(index) = self
            .camera_key_index
            .filter(|&i| i < self.camera_keys.len())
        else {
            self.status = "Select a camera key first".into();
            return;
        };
        if self.camera_keys.len() <= 1 {
            self.status = "Keep at least one camera key".into();
            return;
        }
        if index == self.camera_keys.len() - 1
            && self.cinematic_markers.iter().any(|marker| {
                marker.time
                    > self.camera_keys[index - 1]
                        .time
                        .max(self.cinematic_duration)
            })
        {
            self.status = "Move cinematic markers before removing the last key".into();
            return;
        }
        self.camera_keys.remove(index);
        self.camera_key_index = Some(index.min(self.camera_keys.len() - 1));
        self.status = "Camera key removed".into();
    }

    fn cinematic_time_limit(&self) -> f64 {
        let duration = self
            .cinematic_duration
            .max(self.camera_keys.last().map_or(0., |key| key.time));
        if duration > 0. {
            duration
        } else {
            1.
        }
    }

    pub fn preview_cinematic_at(&mut self, time: f64) {
        let result = self.cinematic_timeline().and_then(|timeline| {
            if !time.is_finite() || time < 0. || time > timeline.duration() {
                return Err("Cinematic preview time is outside the timeline".into());
            }
            timeline.sample(time)
        });
        match result {
            Ok(pose) => {
                self.camera_preview_time = time;
                self.camera.apply_cinematic_pose(pose);
                self.status = format!("Cinematic preview | {time:.2}s");
            }
            Err(error) => self.status = error,
        }
    }

    pub fn add_cinematic_marker(&mut self) {
        if self.camera_keys.is_empty() {
            self.status = "Capture or load a camera sequence first".into();
            return;
        }
        if self.cinematic_markers.len() >= 65_536 {
            self.status = "Cinematic marker limit reached".into();
            return;
        }
        let time = self.camera_preview_time.min(self.cinematic_time_limit());
        self.cinematic_markers.push(gana_runtime::TimelineEvent {
            time,
            name: format!("Cue {}", self.cinematic_markers.len() + 1),
        });
        self.cinematic_marker_index = Some(self.cinematic_markers.len() - 1);
        self.status = format!("Cinematic marker added at {time:.2}s");
    }

    pub fn remove_cinematic_marker(&mut self) {
        let removed = self.cinematic_markers.pop().is_some();
        self.cinematic_marker_index = self.cinematic_markers.len().checked_sub(1);
        self.status = if removed {
            "Last cinematic marker removed"
        } else {
            "No cinematic markers"
        }
        .into();
    }

    pub fn remove_selected_cinematic_marker(&mut self) {
        let Some(index) = self
            .cinematic_marker_index
            .filter(|&i| i < self.cinematic_markers.len())
        else {
            self.status = "Select a cinematic marker first".into();
            return;
        };
        self.cinematic_markers.remove(index);
        self.cinematic_marker_index = if self.cinematic_markers.is_empty() {
            None
        } else {
            Some(index.min(self.cinematic_markers.len() - 1))
        };
        self.status = "Selected cinematic marker removed".into();
    }

    pub fn cinematic_timeline(&self) -> Result<gana_runtime::CinematicTimeline, String> {
        let camera =
            gana_runtime::CameraSequence::new(self.camera_keys.clone(), self.camera_interpolation)?;
        let duration = self.cinematic_duration.max(camera.duration());
        let duration = if duration > 0. { duration } else { 1. };
        gana_runtime::CinematicTimeline::new(camera, self.cinematic_markers.clone(), duration)
    }

    pub fn bind_scene_cinematic(&mut self) -> Result<(), String> {
        let text = self.cinematic_timeline()?.encode()?;
        if text.len() > gana_core::scene_io::MAX_SCENE_CINEMATIC_BYTES {
            return Err("Scene cinematic exceeds size limit".into());
        }
        if self.scene.cinematic_timeline.as_ref() != Some(&text) {
            self.checkpoint();
            self.scene.cinematic_timeline = Some(text);
        }
        self.status = "Cinematic timeline bound to scene".into();
        Ok(())
    }

    pub fn edit_scene_cinematic(&mut self) -> Result<(), String> {
        let text = self
            .scene
            .cinematic_timeline
            .clone()
            .ok_or("Scene has no cinematic timeline")?;
        self.load_cinematic_timeline(&text)
    }

    pub fn remove_scene_cinematic(&mut self) {
        if self.scene.cinematic_timeline.is_some() {
            self.checkpoint();
            self.scene.cinematic_timeline = None;
            self.status = "Scene cinematic removed".into();
        } else {
            self.status = "Scene has no cinematic timeline".into();
        }
    }

    pub fn start_scene_cinematic_play(&mut self) {
        if self.play.is_some() {
            self.status = "Stop Play before starting a cinematic".into();
            return;
        }
        if self.scene.cinematic_timeline.is_none() {
            self.status = "Scene has no cinematic timeline".into();
            return;
        }
        let (roll, fov) = (self.camera.roll, self.camera.vertical_fov);
        self.start_play();
        if let Some(play) = &mut self.play {
            match play.start_scene_cinematic(false) {
                Ok(()) => {
                    self.cinematic_return_angles =
                        Some((self.camera.yaw, self.camera.pitch, roll, fov));
                    self.update_play_camera();
                    self.status = "Scene cinematic playing".into();
                }
                Err(error) => self.status = error,
            }
        }
    }

    pub fn start_cinematic_play(&mut self) {
        if self.play.is_some() {
            self.status = "Stop Play before starting a cinematic".into();
            return;
        }
        let timeline = match self.cinematic_timeline() {
            Ok(timeline) => timeline,
            Err(error) => {
                self.status = error;
                return;
            }
        };
        let (roll, fov) = (self.camera.roll, self.camera.vertical_fov);
        self.start_play();
        if let Some(play) = &mut self.play {
            self.cinematic_return_angles = Some((self.camera.yaw, self.camera.pitch, roll, fov));
            play.start_cinematic(timeline, false);
            self.update_play_camera();
            self.status = "Cinematic playing".into();
        }
    }

    pub fn stop_cinematic_camera(&mut self) {
        if let Some(play) = &mut self.play {
            play.stop_cinematic();
            if let Some((yaw, pitch, roll, fov)) = self.cinematic_return_angles.take() {
                self.camera.yaw = yaw;
                self.camera.pitch = pitch;
                self.camera.roll = roll;
                self.camera.vertical_fov = fov;
            }
            self.update_play_camera();
            self.status = "Cinematic camera stopped".into();
        }
    }

    pub fn load_cinematic_timeline(&mut self, text: &str) -> Result<(), String> {
        let timeline = gana_runtime::CinematicTimeline::decode(text)?;
        self.camera_keys = timeline.camera().keys().to_vec();
        self.camera_key_index = Some(0);
        self.camera_interpolation = timeline.camera().interpolation();
        self.cinematic_markers = timeline.events().to_vec();
        self.cinematic_marker_index = (!self.cinematic_markers.is_empty()).then_some(0);
        self.cinematic_duration = timeline.duration();
        self.camera_preview_time = 0.;
        self.status = "Cinematic timeline loaded".into();
        Ok(())
    }

    pub fn encode_camera_sequence(&self) -> Result<String, String> {
        gana_runtime::CameraSequence::new(self.camera_keys.clone(), self.camera_interpolation)?
            .encode()
    }

    pub fn load_camera_sequence(&mut self, text: &str) -> Result<(), String> {
        let sequence = gana_runtime::CameraSequence::decode(text)?;
        self.camera_keys = sequence.keys().to_vec();
        self.camera_key_index = Some(0);
        self.cinematic_markers.clear();
        self.cinematic_marker_index = None;
        self.cinematic_duration = 0.;
        self.camera_preview_time = 0.;
        self.camera_interpolation = sequence.interpolation();
        self.status = format!("Camera sequence loaded | {} keys", self.camera_keys.len());
        Ok(())
    }

    pub fn preview_camera_sequence(&mut self) {
        let time = self.camera_keys.last().map_or(0., |key| key.time * 0.5);
        self.preview_camera_sequence_at(time);
    }

    pub fn preview_camera_sequence_at(&mut self, time: f64) {
        let result =
            gana_runtime::CameraSequence::new(self.camera_keys.clone(), self.camera_interpolation)
                .and_then(|sequence| {
                    if !time.is_finite() || time < 0. || time > sequence.duration() {
                        return Err("Camera preview time is outside the sequence".into());
                    }
                    sequence.sample(time).map(|pose| (time, pose))
                });
        match result {
            Ok((time, pose)) => {
                self.camera_preview_time = time;
                self.camera.apply_cinematic_pose(pose);
                self.status = format!("Camera sequence preview | {time:.2}s");
            }
            Err(error) => self.status = error,
        }
    }

    pub fn cycle_camera_interpolation(&mut self) {
        use gana_runtime::CameraInterpolation::*;
        self.camera_interpolation = match self.camera_interpolation {
            Linear => Smooth,
            Smooth => Cubic,
            Cubic => Linear,
        };
        self.status = format!("Camera interpolation | {:?}", self.camera_interpolation);
    }

    pub fn clear_camera_sequence(&mut self) {
        self.camera_keys.clear();
        self.camera_key_index = None;
        self.cinematic_markers.clear();
        self.cinematic_marker_index = None;
        self.cinematic_duration = 0.;
        self.camera_preview_time = 0.;
        self.status = "Camera sequence cleared".into();
    }

    pub fn set_scene_camera(&mut self, clear: bool) {
        let camera = if clear {
            None
        } else {
            let camera = gana_core::SceneCamera {
                position: self.camera.position.array(),
                yaw: self.camera.yaw,
                pitch: self.camera.pitch,
            };
            if let Err(error) = camera.validate() {
                self.status = error;
                return;
            }
            Some(camera)
        };
        if self.scene.scene_camera != camera {
            self.checkpoint();
            self.scene.scene_camera = camera;
        }
        self.status = if clear {
            "Scene camera cleared"
        } else {
            "Scene camera set from view"
        }
        .into();
    }

    pub fn view_scene_camera(&mut self) {
        let Some(camera) = self.scene.scene_camera else {
            self.status = "No scene camera has been set".into();
            return;
        };
        if let Err(error) = camera.validate() {
            self.status = error;
            return;
        }
        self.camera.position = V3::from(camera.position);
        self.camera.yaw = camera.yaw;
        self.camera.pitch = camera.pitch;
        self.camera.roll = 0.;
        self.camera.vertical_fov = crate::math::Frustum::FOV;
        self.status = "Viewing scene camera".into();
    }

    pub fn advance_particles(&mut self, seconds: f64) {
        if let (Some(play), Some(particles)) = (&self.play, &mut self.scene_particles) {
            match particles.advance(play.scene(), seconds) {
                Ok(_) => particles.instances_with_bounds(
                    &mut self.particle_instances,
                    &mut self.particle_batches,
                ),
                Err(error) => self.status = format!("Particle playback failed: {error}"),
            }
        }
    }

    pub fn update_play_camera(&mut self) {
        if let Some(play) = &self.play {
            match play.camera_pose(&self.play_rig, self.camera.yaw, self.camera.pitch) {
                Ok(pose) => {
                    self.camera.position = V3::from(pose.position);
                    if let Some(cinematic) = play.cinematic_pose().ok().flatten() {
                        self.camera.apply_cinematic_pose(cinematic);
                    } else if self.play_rig.mode == gana_runtime::CameraMode::Scene {
                        if let Some(camera) = self.scene.scene_camera {
                            self.camera.yaw = camera.yaw;
                            self.camera.pitch = camera.pitch;
                        }
                    }
                }
                Err(error) => self.status = error,
            }
        }
    }

    pub fn toggle_play_camera(&mut self) {
        use gana_runtime::CameraMode;
        self.play_rig.mode = match self.play_rig.mode {
            CameraMode::FirstPerson => CameraMode::ThirdPerson,
            CameraMode::ThirdPerson if self.scene.scene_camera.is_some() => CameraMode::Scene,
            CameraMode::ThirdPerson | CameraMode::Scene => CameraMode::FirstPerson,
        };
        self.update_play_camera();
    }

    pub fn toggle_play_pause(&mut self) {
        if let Some(play) = &mut self.play {
            let paused = !play.paused();
            play.set_paused(paused);
            self.play_tick = Some(std::time::Instant::now());
            self.status = if paused {
                "Play paused. Press P to resume or Esc to stop"
            } else {
                "Playing. Press P to pause or Esc to stop"
            }
            .into();
            self.update_play_camera();
        }
    }

    pub fn step_play(&mut self) {
        if let Some(play) = &mut self.play {
            let result = play.step_once();
            let stepped = result.is_ok();
            match result {
                Ok(()) => {
                    self.status = "Play stepped".into();
                    let events = play.drain_trigger_events();
                    let signals = play.drain_graph_signals();
                    if let Some(event) = events.last() {
                        self.status = format!(
                            "Trigger {}: {} object {}",
                            event.trigger,
                            if event.entered {
                                "entered by"
                            } else {
                                "exited by"
                            },
                            event.other
                        );
                    } else if let Some(signal) = signals.last() {
                        self.status = format!("Graph signal {signal}");
                    }
                }
                Err(error) => self.status = error,
            }
            self.update_play_camera();
            if stepped {
                self.advance_particles(1. / 60.);
            }
        }
    }

    pub fn stop_play(&mut self) {
        self.cinematic_return_angles = None;
        if self.play.take().is_some() {
            self.scene_particles = None;
            self.particle_instances.clear();
            self.particle_batches.clear();
            self.play_tick = None;
            self.play_rig = Default::default();
            if let Some(camera) = self.saved_camera.take() {
                self.camera = camera;
            }
            self.status = "Play stopped".into();
        }
    }

    /// Edit the selected object's local box collider.
    pub fn toggle_mesh_ray_collider(&mut self) {
        let Some(object) = self.selected.and_then(|i| self.scene.objects.get(i)) else {
            self.status = "Select an imported mesh first".into();
            return;
        };
        let id = object.id;
        if let Some(index) = self.scene.mesh_ray_colliders.iter().position(|&v| v == id) {
            self.checkpoint();
            self.scene.mesh_ray_colliders.remove(index);
            self.status = "Mesh ray collider removed".into();
            return;
        }
        if self.scene.mesh_ray_colliders.len() >= 4096 {
            self.status = "Mesh ray collider limit reached".into();
            return;
        }
        let Some(mesh) = object.mesh else {
            self.status = "Select an imported mesh first".into();
            return;
        };
        if self.scene.terrain(mesh).is_some()
            || self.scene.box_colliders.iter().any(|c| c.object == id)
            || self.scene.asset(mesh).is_none()
        {
            self.status = "Use a mesh without terrain or a box collider".into();
            return;
        }
        self.checkpoint();
        self.scene.mesh_ray_colliders.push(id);
        self.status = "Mesh ray collider added".into();
    }

    pub fn edit_box_collider(&mut self, action: u8) {
        let result = (|| -> Result<Option<Vec<gana_core::BoxCollider>>, String> {
            let object = self
                .selected
                .and_then(|i| self.scene.objects.get(i))
                .ok_or("Select an object first")?;
            let mut boxes = self.scene.box_colliders.clone();
            let index = boxes.iter().position(|c| c.object == object.id);
            if action == 0 {
                if self.scene.mesh_ray_colliders.contains(&object.id) {
                    return Err("Remove the mesh ray collider first".into());
                }
                if index.is_some() {
                    return Ok(None);
                }
                if boxes.len() >= 4096 {
                    return Err("Box collider limit reached".into());
                }
                let bounds = object
                    .mesh
                    .and_then(|id| self.scene.asset(id))
                    .map_or([[-0.5; 3], [0.5; 3]], |a| a.mesh.bounds());
                let half_extents =
                    std::array::from_fn(|i| bounds[0][i].abs().max(bounds[1][i].abs()).max(0.001));
                let collider = gana_core::BoxCollider {
                    object: object.id,
                    half_extents,
                    trigger: false,
                    body: None,
                };
                collider.validate()?;
                boxes.push(collider);
            } else {
                let i = index.ok_or("Add a box collider first")?;
                match action {
                    1 => {
                        if boxes[i].body.is_some() {
                            return Err("Disable dynamic motion before enabling a trigger".into());
                        }
                        boxes[i].trigger = !boxes[i].trigger;
                    }
                    2 => {
                        boxes.remove(i);
                    }
                    3 | 4 => {
                        let factor = if action == 3 { 1.25 } else { 0.8 };
                        boxes[i].half_extents = boxes[i]
                            .half_extents
                            .map(|v| (v * factor).clamp(0.001, 1000.));
                    }
                    _ => return Err("Invalid collider action".into()),
                }
            }
            Ok(Some(boxes))
        })();
        match result {
            Ok(Some(boxes)) => {
                let mut next = self.scene.clone();
                next.box_colliders = boxes.clone();
                if action == 2 {
                    let id = self.scene.objects[self.selected.unwrap()].id;
                    next.box_distance_limits.retain(|l| l.a != id && l.b != id);
                }
                if let Err(error) = next.validate_box_distance_limits() {
                    self.status = error;
                    return;
                }
                self.checkpoint();
                self.scene.box_colliders = boxes;
                if action == 2 {
                    let id = self.scene.objects[self.selected.unwrap()].id;
                    self.scene
                        .box_distance_limits
                        .retain(|l| l.a != id && l.b != id);
                    self.scene.clear_box_collision_filter(id);
                }
                self.status = "Box collider updated".into();
            }
            Ok(None) => self.status = "Object already has a box collider".into(),
            Err(error) => self.status = error,
        }
    }

    pub fn edit_box_body(&mut self, action: u8) {
        let result = (|| -> Result<Vec<gana_core::BoxCollider>, String> {
            let object = self
                .selected
                .and_then(|i| self.scene.objects.get(i))
                .ok_or("Select an object first")?;
            let mut boxes = self.scene.box_colliders.clone();
            let collider = boxes
                .iter_mut()
                .find(|c| c.object == object.id)
                .ok_or("Add a box collider first")?;
            match action {
                0 if collider.body.is_some() => collider.body = None,
                0 => {
                    if collider.trigger
                        || object.parent.is_some()
                        || self
                            .scene
                            .objects
                            .iter()
                            .any(|o| o.parent == Some(object.id))
                        || object
                            .mesh
                            .is_some_and(|id| self.scene.terrain(id).is_some())
                        || object.transform.rotation.iter().any(|v| *v != 0.)
                        || object
                            .transform
                            .scale
                            .iter()
                            .any(|v| !(0.001..=1000.).contains(v))
                    {
                        return Err("Dynamic boxes need an unrotated leaf root with positive scale and no trigger or terrain".into());
                    }
                    collider.body = Some(Default::default());
                }
                1..=3 => {
                    let body = collider.body.as_mut().ok_or("Enable dynamic box first")?;
                    match action {
                        1 => body.mass = (body.mass * 2.).min(1e6),
                        2 => body.mass = (body.mass * 0.5).max(0.001),
                        _ => body.restitution = if body.restitution > 0. { 0. } else { 0.7 },
                    }
                }
                4..=7 => {
                    let body = collider.body.as_mut().ok_or("Enable dynamic box first")?;
                    match action {
                        4 => {
                            body.buoyancy = if body.buoyancy.is_some() {
                                None
                            } else {
                                Some(Default::default())
                            }
                        }
                        5 | 6 => {
                            let water =
                                body.buoyancy.as_mut().ok_or("Enable box buoyancy first")?;
                            water.density_ratio = (water.density_ratio
                                + if action == 5 { 0.25 } else { -0.25 })
                            .clamp(0., 10.);
                        }
                        _ => {
                            let water =
                                body.buoyancy.as_mut().ok_or("Enable box buoyancy first")?;
                            water.drag = if water.drag > 0. { 0. } else { 2. };
                        }
                    }
                }
                _ => return Err("Invalid body action".into()),
            }
            collider.validate()?;
            let mut next = self.scene.clone();
            next.box_colliders = boxes.clone();
            next.validate_box_distance_limits()?;
            Ok(boxes)
        })();
        match result {
            Ok(boxes) => {
                self.checkpoint();
                self.scene.box_colliders = boxes;
                self.status = "Box body updated".into();
            }
            Err(error) => self.status = error,
        }
    }

    pub fn checkpoint(&mut self) {
        self.water_preview = None;
        self.stop_particle_preview();
        self.undo.push(EditSnapshot {
            scene: self.scene.clone(),
            hlod_groups: self.hlod_groups.clone(),
        });
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
    }

    pub fn assign_virtual_texture(
        &mut self,
        binding: gana_core::VirtualTextureBinding,
    ) -> Result<(), String> {
        self.scene.validate_virtual_texture_binding(&binding)?;
        if self.scene.virtual_texture_bindings.contains(&binding) {
            return Ok(());
        }
        self.checkpoint();
        self.scene.set_virtual_texture_binding(binding)?;
        self.status = "Virtual texture assigned to mesh material".into();
        Ok(())
    }

    pub fn remove_virtual_texture(
        &mut self,
        mesh: u64,
        slot: u32,
        channel: gana_core::MaterialTextureChannel,
    ) {
        let matches = |b: &gana_core::VirtualTextureBinding| {
            b.mesh == mesh && b.material == slot && b.channel == channel
        };
        if self.scene.virtual_texture_bindings.iter().any(matches) {
            self.checkpoint();
            self.scene.virtual_texture_bindings.retain(|b| !matches(b));
            self.status = "Virtual texture removed".into();
        }
    }
    pub fn toggle_snap(&mut self) {
        self.snap = !self.snap;
        self.status = if self.snap {
            "Snapping on"
        } else {
            "Snapping off"
        }
        .into();
    }
    fn normalize_selection(&mut self) {
        self.stop_particle_preview();
        if self.selected.is_some_and(|i| i >= self.scene.objects.len()) {
            self.selected = self.scene.objects.len().checked_sub(1);
        }
        self.edit = None;
        self.drag = None;
        self.parenting = None;
        self.distance_source = None;
        self.asset_scroll = self
            .asset_scroll
            .min(self.scene.assets.len().saturating_sub(7));
        self.list_scroll = self
            .list_scroll
            .min(self.scene.objects.len().saturating_sub(7));
    }
    pub fn undo(&mut self) {
        self.water_preview = None;
        let selected_id = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .map(|o| o.id);
        if let Some(old) = self.undo.pop() {
            let groups_changed = self.hlod_groups != old.hlod_groups;
            self.redo.push(EditSnapshot {
                scene: std::mem::replace(&mut self.scene, old.scene),
                hlod_groups: std::mem::replace(&mut self.hlod_groups, old.hlod_groups),
            });
            self.hlod_dirty |= groups_changed;
            self.dirty = true;
            self.normalize_selection();
            self.selected =
                selected_id.and_then(|id| self.scene.objects.iter().position(|o| o.id == id));
            self.reveal_selection();
            self.status = "Undo".into();
        }
    }
    pub fn redo(&mut self) {
        self.water_preview = None;
        let selected_id = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .map(|o| o.id);
        if let Some(next) = self.redo.pop() {
            let groups_changed = self.hlod_groups != next.hlod_groups;
            self.undo.push(EditSnapshot {
                scene: std::mem::replace(&mut self.scene, next.scene),
                hlod_groups: std::mem::replace(&mut self.hlod_groups, next.hlod_groups),
            });
            self.hlod_dirty |= groups_changed;
            self.dirty = true;
            self.normalize_selection();
            self.selected =
                selected_id.and_then(|id| self.scene.objects.iter().position(|o| o.id == id));
            self.reveal_selection();
            self.status = "Redo".into();
        }
    }
    fn unique_name(&self, base: &str) -> String {
        if !self.scene.objects.iter().any(|o| o.name == base) {
            return base.into();
        }
        for n in 2..=100_001 {
            let name = format!("{base} {n}");
            if !self.scene.objects.iter().any(|o| o.name == name) {
                return name;
            }
        }
        format!("{base} {}", self.scene.objects.len())
    }
    pub fn add_cube(&mut self) {
        let Some(id) = self.scene.next_id() else {
            self.status = "No object IDs available".into();
            return;
        };
        self.checkpoint();
        let name = self.unique_name("Cube");
        let x = if self.scene.objects.is_empty() {
            0.
        } else {
            self.scene.objects.len() as f32 * 1.5
        };
        self.scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: None,
            material: None,
            name,
            transform: Transform {
                position: [x, 0.5, 0.],
                ..Transform::default()
            },
        });
        self.selected = Some(self.scene.objects.len() - 1);
        self.reveal_selection();
        self.status = "Cube added".into();
    }
    pub fn add_terrain(&mut self) {
        match gana_core::HeightField::flat(33, 33, 1., 0.) {
            Ok(field) => self.add_terrain_field(field),
            Err(error) => self.status = error,
        }
    }

    pub fn show_water_inspector(&mut self) {
        self.lighting_view = false;
        self.material_view = false;
        self.audio_view = false;
        self.particle_page = None;
        self.water_view = true;
        self.edit = None;
        self.status = "Scene water wave inspector".into();
    }

    fn current_water_wave_index(&self) -> Option<usize> {
        let count = self.scene.water_waves.waves().len();
        (count > 0).then(|| self.water_wave_index % count)
    }

    pub fn next_water_wave(&mut self) {
        if let Some(index) = self.current_water_wave_index() {
            let count = self.scene.water_waves.waves().len();
            self.water_wave_index = (index + 1) % count;
            self.status = format!("Water wave {} of {}", self.water_wave_index + 1, count);
        } else {
            self.status = "Scene has no water waves".into();
        }
    }

    pub fn change_water_wave_count(&mut self, add: bool) {
        let mut waves = self.scene.water_waves.waves().to_vec();
        let next_index = if add {
            if waves.len() >= 16 {
                self.status = "Water wave limit reached".into();
                return;
            }
            let mut wave = waves
                .last()
                .copied()
                .unwrap_or(gana_core::WaterWaves::gentle().waves()[0]);
            if !waves.is_empty() {
                let [x, z] = wave.direction;
                wave.direction = [-z, x];
                wave.amplitude *= 0.5;
                wave.phase = 0.;
            }
            waves.push(wave);
            waves.len() - 1
        } else {
            let Some(index) = self.current_water_wave_index() else {
                self.status = "Scene has no water waves".into();
                return;
            };
            waves.remove(index);
            index.saturating_sub(1)
        };
        match gana_core::WaterWaves::new(waves) {
            Ok(waves) => {
                self.checkpoint();
                self.scene.water_waves = waves;
                self.water_wave_index = next_index;
                self.status = if self.scene.water_waves.waves().is_empty() {
                    "Scene has no water waves".into()
                } else {
                    format!(
                        "Water wave {} of {}",
                        next_index + 1,
                        self.scene.water_waves.waves().len()
                    )
                };
            }
            Err(error) => self.status = error,
        }
    }

    pub fn water_wave_value(&self, channel: usize) -> Option<f32> {
        let wave = self
            .scene
            .water_waves
            .waves()
            .get(self.current_water_wave_index()?)?;
        match channel {
            0 => Some(wave.amplitude),
            1 => Some(wave.wavelength),
            2 => Some(wave.speed),
            3 => Some(wave.direction[1].atan2(wave.direction[0]).to_degrees()),
            4 => Some(wave.phase),
            _ => None,
        }
    }

    fn set_water_wave_value(&mut self, channel: usize, value: f32) -> Result<(), String> {
        if !value.is_finite() {
            return Err("Water wave value must be finite".into());
        }
        let index = self
            .current_water_wave_index()
            .ok_or("Scene has no water waves")?;
        let mut waves = self.scene.water_waves.waves().to_vec();
        let wave = &mut waves[index];
        match channel {
            0 => wave.amplitude = value,
            1 => wave.wavelength = value,
            2 => wave.speed = value,
            3 if (-360. ..=360.).contains(&value) => {
                let (sin, cos) = value.to_radians().sin_cos();
                wave.direction = [cos, sin];
            }
            4 => wave.phase = value,
            _ => return Err("Invalid water wave field or direction".into()),
        }
        let waves = gana_core::WaterWaves::new(waves)?;
        if waves != self.scene.water_waves {
            self.checkpoint();
            self.scene.water_waves = waves;
        }
        Ok(())
    }

    /// Transform the shared scene wave field as one undoable edit.
    pub fn transform_water_waves(&mut self, rotate: bool, positive: bool) {
        if self.scene.water_waves.waves().is_empty() {
            self.status = "Select a wave preset first".into();
            return;
        }
        let result = if rotate {
            let angle = 15_f32.to_radians();
            self.scene
                .water_waves
                .rotated(if positive { angle } else { -angle })
        } else {
            self.scene
                .water_waves
                .scaled_wavelengths(if positive { 1.5 } else { 2. / 3. })
        };
        match result {
            Ok(waves) if waves != self.scene.water_waves => {
                self.checkpoint();
                self.scene.water_waves = waves;
                self.status = "Scene water waves updated".into();
            }
            Ok(_) => self.status = "Water waves unchanged".into(),
            Err(error) => self.status = error,
        }
    }

    /// Edit the shared scene wave field. Actions select presets or scale the current field.
    pub fn edit_water_waves(&mut self, action: u8) {
        let result = (|| -> Result<gana_core::WaterWaves, String> {
            match action {
                0 => Ok(gana_core::WaterWaves::gentle()),
                1 => {
                    let mut waves = gana_core::WaterWaves::gentle().waves().to_vec();
                    for wave in &mut waves {
                        wave.amplitude *= 3.;
                        wave.speed *= 1.5;
                    }
                    gana_core::WaterWaves::new(waves)
                }
                2 => gana_core::WaterWaves::new(Vec::new()),
                3..=6 => {
                    let mut waves = self.scene.water_waves.waves().to_vec();
                    if waves.is_empty() {
                        return Err("Select a wave preset first".into());
                    }
                    for wave in &mut waves {
                        match action {
                            3 => wave.amplitude = (wave.amplitude * 1.5).clamp(-1e4, 1e4),
                            4 => wave.amplitude *= 2. / 3.,
                            5 => wave.speed = (wave.speed * 1.5).clamp(-1e4, 1e4),
                            _ => wave.speed *= 2. / 3.,
                        }
                    }
                    gana_core::WaterWaves::new(waves)
                }
                _ => Err("Invalid water wave action".into()),
            }
        })();
        match result {
            Ok(waves) if waves != self.scene.water_waves => {
                self.checkpoint();
                self.scene.water_waves = waves;
                self.status = "Scene water waves updated".into();
            }
            Ok(_) => self.status = "Water waves unchanged".into(),
            Err(error) => self.status = error,
        }
    }

    pub fn toggle_water_preview(&mut self) {
        if self.water_preview.take().is_some() {
            self.status = "Water wave preview stopped".into();
            return;
        }
        if self.play.is_some() || self.player_mode {
            self.status = "Water preview is available in the editor".into();
            return;
        }
        let Some(object) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .filter(|o| o.mesh == Some(gana_core::water_mesh_id()))
        else {
            self.status = "Select a water surface first".into();
            return;
        };
        match gana_core::water_wave_mesh(&self.scene.water_waves, 0., 24) {
            Ok(mesh) => {
                self.water_preview = Some(WaterPreview {
                    object: object.id,
                    seconds: 0.,
                    mesh,
                    paused: false,
                });
                self.status = "Water wave preview on".into();
            }
            Err(error) => self.status = error,
        }
    }

    pub fn advance_water_preview(&mut self, seconds: f64) {
        let Some(preview) = self.water_preview.as_mut() else {
            return;
        };
        if preview.paused || !seconds.is_finite() || !(0. ..=0.1).contains(&seconds) {
            return;
        }
        let time = preview.seconds + seconds;
        match gana_core::water_wave_mesh(&self.scene.water_waves, time, 24) {
            Ok(mesh) => {
                preview.seconds = time;
                preview.mesh = mesh;
            }
            Err(error) => {
                self.water_preview = None;
                self.status = error;
            }
        }
    }

    pub fn toggle_water_preview_pause(&mut self) {
        if let Some(preview) = &mut self.water_preview {
            preview.paused = !preview.paused;
            self.status = if preview.paused {
                "Water preview paused"
            } else {
                "Water preview resumed"
            }
            .into();
        } else {
            self.status = "Start water preview first".into();
        }
    }

    pub fn step_water_preview(&mut self) {
        if self
            .water_preview
            .as_ref()
            .is_none_or(|preview| !preview.paused)
        {
            self.status = "Pause water preview first".into();
            return;
        }
        self.water_preview.as_mut().unwrap().paused = false;
        self.advance_water_preview(1. / 60.);
        if let Some(preview) = &mut self.water_preview {
            preview.paused = true;
            self.status = "Water preview stepped".into();
        }
    }

    pub fn add_water(&mut self) {
        let result = (|| -> Result<Scene, String> {
            let id = self.scene.next_id().ok_or("No object IDs available")?;
            let asset = MeshAsset::new("Water".into(), gana_core::water_mesh()?)?;
            let mut next = self.scene.clone();
            let mesh = next.add_asset(asset)?;
            next.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: self.unique_name("Water"),
                transform: Transform {
                    position: [0., 0.5, 0.],
                    scale: [16., 2., 16.],
                    ..Default::default()
                },
            });
            Ok(next)
        })();
        match result {
            Ok(scene) => {
                self.checkpoint();
                self.scene = scene;
                self.selected = Some(self.scene.objects.len() - 1);
                self.terrain_path = None;
                self.terrain_brush = None;
                self.vegetation_paint = None;
                self.terrain_paint = None;
                self.terrain_hover = None;
                self.lighting_view = false;
                self.material_view = false;
                self.audio_view = false;
                self.water_view = false;
                self.particle_page = None;
                self.reveal_selection();
                self.status = "Water surface added".into();
            }
            Err(error) => self.status = error,
        }
    }

    pub fn add_terrain_field(&mut self, field: gana_core::HeightField) {
        let result = (|| -> Result<(Scene, usize), String> {
            let id = self.scene.next_id().ok_or("No object IDs available")?;

            let asset = MeshAsset::new("Terrain".into(), field.to_mesh()?)?;
            let mut next = self.scene.clone();
            let mesh = next.add_asset(asset)?;
            if next.terrain(mesh).is_none() {
                next.terrains.push(gana_core::TerrainAsset { mesh, field });
            }
            let name = self.unique_name("Terrain");
            next.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name,
                transform: Transform::default(),
            });
            let index = next.objects.len() - 1;
            Ok((next, index))
        })();
        match result {
            Ok((scene, index)) => {
                self.checkpoint();
                self.scene = scene;
                self.selected = Some(index);
                self.lighting_view = false;
                self.material_view = false;
                self.audio_view = false;
                self.water_view = false;
                self.particle_page = None;
                self.terrain_brush = None;
                self.vegetation_paint = None;
                self.terrain_paint = None;
                self.terrain_hover = None;
                self.reveal_selection();
                self.status = "Terrain added".into();
            }
            Err(error) => self.status = error,
        }
    }

    pub fn start_terrain_sculpt(&mut self, mode: gana_core::BrushMode) {
        self.vegetation_paint = None;
        let terrain = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .and_then(|o| o.mesh)
            .and_then(|id| self.scene.terrain(id));
        if terrain.is_none() {
            self.status = "Select a terrain first".into();
            return;
        }
        self.terrain_path = None;
        let radius = self.terrain_brush.map_or(3., |b| b.radius);
        self.terrain_brush = Some(gana_core::Brush {
            mode,
            radius,
            strength: if matches!(
                mode,
                gana_core::BrushMode::Smooth | gana_core::BrushMode::Flatten
            ) {
                0.5
            } else {
                1.
            },
        });
        self.terrain_paint = None;
        self.lighting_view = false;
        self.material_view = false;
        self.audio_view = false;
        self.water_view = false;
        self.particle_page = None;
        self.terrain_hover = None;
        self.status = format!("Terrain {mode:?} -- click to sculpt, Esc to exit");
    }

    pub fn start_terrain_paint(&mut self, layer: usize) {
        self.vegetation_paint = None;
        if layer >= 4 || !crate::terrain_toolbar::visible(self) {
            self.status = "Select a terrain first".into();
            return;
        }
        self.terrain_path = None;
        let radius = self.terrain_brush.map_or(3., |b| b.radius);
        self.terrain_brush = Some(gana_core::Brush {
            mode: gana_core::BrushMode::Raise,
            radius,
            strength: 1.,
        });
        self.terrain_paint = Some(layer);
        self.terrain_hover = None;
        self.status = format!(
            "Paint {} -- drag on terrain",
            ["Base", "Grass", "Soil", "Rock"][layer]
        );
    }

    pub fn terrain_hit(&self, p: (f32, f32), w: f32, h: f32) -> Option<[f32; 3]> {
        let index = self.selected?;
        let mesh = self.scene.objects.get(index)?.mesh?;
        let field = self.scene.terrain(mesh)?;
        let world = *self.scene.world_transforms().ok()?.get(index)?;
        let inverse = world.inverse()?;
        field.raycast(
            inverse.point(self.camera.position.array()),
            inverse.vector(self.camera.ray(p.0, p.1, w, h).array()),
        )
    }

    pub fn start_terrain_path(&mut self) {
        let Some(object) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .filter(|o| o.mesh.is_some_and(|id| self.scene.terrain(id).is_some()))
        else {
            self.status = "Select a terrain first".into();
            return;
        };
        self.terrain_path = Some(TerrainPath {
            object: object.id,
            points: Vec::new(),
        });
        self.terrain_brush = None;
        self.vegetation_paint = None;
        self.terrain_paint = None;
        self.terrain_hover = None;
        self.status = "Click terrain to add path points, Enter to finish, Esc to cancel".into();
    }

    pub fn add_path_point(&mut self, p: (f32, f32), w: f32, h: f32) {
        let Some(path) = &self.terrain_path else {
            return;
        };
        if self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .map(|o| o.id)
            != Some(path.object)
        {
            self.cancel_terrain_path();
            return;
        }
        let Some(hit) = self.terrain_hit(p, w, h) else {
            return;
        };
        let path = self.terrain_path.as_mut().unwrap();
        if path.points.len() >= 64 {
            self.status = "Path point limit reached".into();
            return;
        }
        if path
            .points
            .last()
            .is_some_and(|last| (last[0] - hit[0]).hypot(last[2] - hit[2]) < 0.01)
        {
            return;
        }
        path.points.push(hit);
        self.status = format!(
            "Path: {} points, Enter to finish, Esc to cancel",
            path.points.len()
        );
    }

    pub fn cancel_terrain_path(&mut self) {
        self.terrain_path = None;
        self.status = "Terrain path cancelled".into();
    }

    pub fn finish_terrain_path(&mut self) {
        let result = (|| -> Result<Option<Scene>, String> {
            let path = self
                .terrain_path
                .as_ref()
                .ok_or("Start a terrain path first")?;
            if path.points.len() < 2 {
                return Err("Add at least two path points".into());
            }
            let index = self
                .selected
                .filter(|&i| {
                    self.scene
                        .objects
                        .get(i)
                        .is_some_and(|o| o.id == path.object)
                })
                .ok_or("Select the terrain used for this path")?;
            let mesh = self.scene.objects[index]
                .mesh
                .ok_or("Select terrain first")?;
            let mut field = self
                .scene
                .terrain(mesh)
                .ok_or("Select terrain first")?
                .clone();
            if field
                .grade_path(
                    &path.points,
                    self.path_half_width,
                    self.path_half_width * 0.75,
                )?
                .is_none()
            {
                return Ok(None);
            }
            self.terrain_scene(index, field).map(Some)
        })();
        match result {
            Ok(scene) => {
                if let Some(scene) = scene {
                    self.checkpoint();
                    self.scene = scene;
                }
                self.terrain_path = None;
                self.status = "Terrain path applied".into();
            }
            Err(error) => self.status = error,
        }
    }

    pub fn adjust_path_width(&mut self, wider: bool) {
        self.path_half_width =
            (self.path_half_width * if wider { 1.5 } else { 1. / 1.5 }).clamp(0.1, 1000.);
        self.status = format!("Path width {:.1}", self.path_half_width * 2.);
    }

    pub fn sculpt_terrain(&mut self, p: (f32, f32), w: f32, h: f32, checkpoint: bool) -> bool {
        if self.vegetation_paint.is_some() {
            return crate::vegetation_paint::paint(self, p, w, h, checkpoint);
        }
        let result = (|| -> Result<Option<Scene>, String> {
            let brush = self.terrain_brush.ok_or("Terrain sculpt is inactive")?;
            let index = self.selected.ok_or("Select a terrain first")?;
            let object = self
                .scene
                .objects
                .get(index)
                .ok_or("Select a terrain first")?;
            let old = object.mesh.ok_or("Select a terrain first")?;
            let mut field = self
                .scene
                .terrain(old)
                .ok_or("Select a terrain first")?
                .clone();
            let Some(hit) = self.terrain_hit(p, w, h) else {
                return Ok(None);
            };
            let changed = if let Some(layer) = self.terrain_paint {
                field.paint([hit[0], hit[2]], brush.radius, 0.8, layer)?
            } else {
                field.sculpt([hit[0], hit[2]], brush)?
            };
            if changed.is_none() {
                return Ok(None);
            }
            self.terrain_scene(index, field).map(Some)
        })();
        match result {
            Ok(Some(scene)) => {
                if checkpoint {
                    self.checkpoint();
                }
                self.scene = scene;
                self.status = if self.terrain_paint.is_some() {
                    "Terrain painted -- drag to paint, Esc to exit"
                } else {
                    "Terrain sculpted -- drag to sculpt, Esc to exit"
                }
                .into();
                true
            }
            Ok(None) => false,
            Err(error) => {
                self.status = error;
                false
            }
        }
    }

    /// Place the selected hierarchy on the highest terrain under its world origin.
    pub fn drop_to_terrain(&mut self) {
        let result = (|| -> Result<Option<Transform>, String> {
            let index = self.selected.ok_or("Select an object first")?;
            let root = self
                .scene
                .objects
                .get(index)
                .ok_or("Select an object first")?;
            let subtree = self.scene.subtree(root.id)?;
            let world = self.scene.world_transforms()?;
            let mut bottom = f32::INFINITY;
            for &i in &subtree {
                let object = &self.scene.objects[i];
                if object
                    .mesh
                    .is_some_and(|id| self.scene.terrain(id).is_some())
                {
                    return Err("Select an object without terrain in its hierarchy".into());
                }
                let bounds = object
                    .mesh
                    .and_then(|id| self.scene.asset(id))
                    .map_or([[-0.5; 3], [0.5; 3]], |a| a.mesh.bounds());
                for corner in 0..8 {
                    let p = world[i].point(std::array::from_fn(|a| bounds[(corner >> a) & 1][a]));
                    bottom = bottom.min(p[1]);
                }
            }
            let mut top = f32::NEG_INFINITY;
            let mut low = f32::INFINITY;
            for (i, object) in self.scene.objects.iter().enumerate() {
                let Some(id) = object.mesh.filter(|id| self.scene.terrain(*id).is_some()) else {
                    continue;
                };
                let bounds = self
                    .scene
                    .asset(id)
                    .ok_or("Missing terrain mesh")?
                    .mesh
                    .bounds();
                for corner in 0..8 {
                    let y =
                        world[i].point(std::array::from_fn(|a| bounds[(corner >> a) & 1][a]))[1];
                    top = top.max(y);
                    low = low.min(y);
                }
            }
            if !top.is_finite() || !low.is_finite() {
                return Err("Add terrain first".into());
            }
            let origin = [
                world[index].translation[0],
                top + 1.,
                world[index].translation[2],
            ];
            let hit = self
                .scene
                .terrain_raycast(origin, [0., -1., 0.], top - low + 2., Some(root.id))?
                .ok_or("No terrain under the selection")?;
            let delta = hit.position[1] - bottom;
            if delta.abs() < 0.00001 {
                return Ok(None);
            }
            let inverse = if let Some(parent) = root.parent {
                let p = self
                    .scene
                    .objects
                    .iter()
                    .position(|o| o.id == parent)
                    .ok_or("Missing parent")?;
                world[p].inverse().ok_or("Parent transform is singular")?
            } else {
                Affine::default()
            };
            let offset = inverse.vector([0., delta, 0.]);
            let mut transform = root.transform.clone();
            for (p, d) in transform.position.iter_mut().zip(offset) {
                *p += d;
            }
            if !transform.position.iter().all(|v| v.is_finite()) {
                return Err("Position overflow".into());
            }
            Ok(Some(transform))
        })();
        match result {
            Ok(Some(transform)) => {
                self.checkpoint();
                self.scene.objects[self.selected.unwrap()].transform = transform;
                self.status = "Selection dropped to terrain".into();
            }
            Ok(None) => self.status = "Selection is already on terrain".into(),
            Err(error) => self.status = error,
        }
    }

    pub fn adjust_terrain_noise(&mut self, amplitude: bool, increase: bool) {
        let factor = if increase { 1.5 } else { 1. / 1.5 };
        if amplitude {
            self.terrain_amplitude = (self.terrain_amplitude * factor).clamp(0.5, 1000.);
        } else {
            self.terrain_wavelength = (self.terrain_wavelength * factor).clamp(1., 1_000_000.);
        }
        self.status = format!(
            "Terrain noise: height {:.1}, size {:.1}",
            self.terrain_amplitude, self.terrain_wavelength
        );
    }

    pub fn generate_terrain_hills(&mut self) {
        let result = (|| -> Result<Scene, String> {
            let index = self.selected.ok_or("Select terrain first")?;
            let field = self
                .scene
                .objects
                .get(index)
                .and_then(|o| o.mesh)
                .and_then(|id| self.scene.terrain(id))
                .ok_or("Select terrain first")?;
            let mut field = field.clone();
            field.generate_noise(gana_core::TerrainNoise {
                seed: self.terrain_seed,
                amplitude: self.terrain_amplitude,
                wavelength: self.terrain_wavelength,
                ..Default::default()
            })?;
            self.terrain_scene(index, field)
        })();
        match result {
            Ok(scene) => {
                self.checkpoint();
                self.scene = scene;
                self.status = format!("Terrain hills generated with seed {}", self.terrain_seed);
            }
            Err(error) => self.status = error,
        }
    }

    pub fn start_connected_erosion(&mut self) {
        if self.terrain_erosion_job.is_some() || self.play.is_some() {
            self.status = "Stop play or cancel the current erosion job first".into();
            return;
        }
        let Some(seed) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .filter(|o| o.mesh.is_some_and(|m| self.scene.terrain(m).is_some()))
            .map(|o| o.id)
        else {
            self.status = "Select terrain first".into();
            return;
        };
        match crate::terrain_erosion_job::ErosionJob::start(&self.scene, seed) {
            Ok(job) => {
                self.terrain_erosion_job = Some(job);
                self.status = "Eroding connected terrain in background".into();
            }
            Err(error) => self.status = error,
        }
    }

    pub fn cancel_connected_erosion(&mut self) {
        self.status = if self.terrain_erosion_job.take().is_some() {
            "Terrain erosion cancelled".into()
        } else {
            "No terrain erosion is running".into()
        };
    }

    pub fn poll_connected_erosion(&mut self) -> bool {
        let Some(job) = self.terrain_erosion_job.as_ref() else {
            return false;
        };
        if self.play.is_some() {
            return true;
        }
        let result = match job.poll() {
            Ok(None) => return true,
            Ok(Some(result)) if job.matches(&self.scene) => Ok(result),
            Ok(Some(_)) => Err("Scene changed during erosion. Run it again".into()),
            Err(error) => Err(error),
        };
        self.terrain_erosion_job = None;
        match result {
            Ok(result) if result.samples > 0 => {
                self.checkpoint();
                self.scene = result.scene;
                self.status = format!(
                    "Eroded {} samples across {} tiles",
                    result.samples, result.tiles
                );
            }
            Ok(_) => self.status = "Terrain has no slopes above the erosion threshold".into(),
            Err(error) => self.status = error,
        }
        false
    }

    pub fn erode_terrain(&mut self) {
        let result = (|| -> Result<Option<(Scene, usize)>, String> {
            let index = self.selected.ok_or("Select terrain first")?;
            let mut field = self
                .scene
                .objects
                .get(index)
                .and_then(|o| o.mesh)
                .and_then(|id| self.scene.terrain(id))
                .ok_or("Select terrain first")?
                .clone();
            let report = field.erode_thermal(Default::default())?;
            if report.changed_samples == 0 {
                return Ok(None);
            }
            Ok(Some((
                self.terrain_scene(index, field)?,
                report.changed_samples,
            )))
        })();
        match result {
            Ok(Some((scene, changed))) => {
                self.checkpoint();
                self.scene = scene;
                self.status = format!("Eroded terrain: {changed} samples changed");
            }
            Ok(None) => self.status = "Terrain has no slopes above the erosion threshold".into(),
            Err(error) => self.status = error,
        }
    }

    pub fn adjust_scatter(&mut self, count: bool, increase: bool) {
        if count {
            self.scatter_count = if increase {
                self.scatter_count.saturating_add(8).min(128)
            } else {
                self.scatter_count.saturating_sub(8).max(1)
            };
        } else {
            self.scatter_radius =
                (self.scatter_radius * if increase { 1.5 } else { 1. / 1.5 }).clamp(1., 1000.);
        }
        self.status = format!(
            "Scatter: {} objects, radius {:.1}",
            self.scatter_count, self.scatter_radius
        );
    }

    pub fn adjust_scatter_rule(&mut self, slope: bool, increase: bool) {
        let direction = if increase { 1. } else { -1. };
        if slope {
            self.scatter_slope = (self.scatter_slope + direction * 5.).clamp(0., 90.);
        } else {
            self.scatter_spacing = (self.scatter_spacing + direction * 0.5).clamp(0., 1000.);
        }
        self.status = format!(
            "Scatter: slope up to {:.0}°, spacing {:.1}",
            self.scatter_slope, self.scatter_spacing
        );
    }

    pub fn adjust_scatter_variation(&mut self, increase: bool) {
        let delta = if increase { 0.1 } else { -0.1 };
        self.scatter_variation = (self.scatter_variation + delta).clamp(0., 0.5);
        self.status = format!("Scatter variation {:.0}%", self.scatter_variation * 100.);
    }

    /// Place shared-mesh copies around a selected leaf object on the terrain.
    pub fn scatter_on_terrain(&mut self) {
        let result = (|| -> Result<Vec<SceneObject>, String> {
            let index = self.selected.ok_or("Select an object first")?;
            let root = self
                .scene
                .objects
                .get(index)
                .ok_or("Select an object first")?;
            if self.scene.subtree(root.id)?.len() != 1
                || self
                    .scene
                    .prefab_links
                    .iter()
                    .any(|l| l.members.iter().any(|m| m.object == root.id))
                || root.mesh.is_some_and(|id| self.scene.terrain(id).is_some())
            {
                return Err("Select a standalone object without children".into());
            }
            let world = self.scene.world_transforms()?;
            let bounds = root
                .mesh
                .and_then(|id| self.scene.asset(id))
                .map_or([[-0.5; 3], [0.5; 3]], |a| a.mesh.bounds());
            let bottom = (0..8)
                .map(|corner| {
                    world[index].point(std::array::from_fn(|a| bounds[(corner >> a) & 1][a]))[1]
                })
                .fold(f32::INFINITY, f32::min);
            let mut top = f32::NEG_INFINITY;
            let mut low = f32::INFINITY;
            for (i, object) in self.scene.objects.iter().enumerate() {
                let Some(id) = object.mesh.filter(|id| self.scene.terrain(*id).is_some()) else {
                    continue;
                };
                let bounds = self
                    .scene
                    .asset(id)
                    .ok_or("Missing terrain mesh")?
                    .mesh
                    .bounds();
                for corner in 0..8 {
                    let y =
                        world[i].point(std::array::from_fn(|a| bounds[(corner >> a) & 1][a]))[1];
                    top = top.max(y);
                    low = low.min(y);
                }
            }
            if !top.is_finite() || !low.is_finite() {
                return Err("Add terrain first".into());
            }
            let inverse = if let Some(parent) = root.parent {
                let p = self
                    .scene
                    .objects
                    .iter()
                    .position(|o| o.id == parent)
                    .ok_or("Missing parent")?;
                world[p].inverse().ok_or("Parent transform is singular")?
            } else {
                Affine::default()
            };
            let first = self.scene.next_id().ok_or("No object IDs available")?;
            let count = self.scatter_count.clamp(1, 128);
            if first.checked_add(count as u64 - 1).is_none() {
                return Err("No object IDs available".into());
            }
            let center = world[index].translation;
            let mut copies = Vec::new();
            let mut occupied = vec![[center[0], center[2]]];
            let min_normal_y = self.scatter_slope.to_radians().cos();
            for n in 0..count {
                let radius =
                    self.scatter_radius.clamp(1., 1000.) * ((n as f32 + 0.5) / count as f32).sqrt();
                let angle = n as f32 * 2.3999632
                    + (root.id % 97) as f32
                    + (self.scatter_seed % 65536) as f32 * 0.618034;
                let dx = radius * angle.cos();
                let dz = radius * angle.sin();
                let origin = [center[0] + dx, top + 1., center[2] + dz];
                if occupied
                    .iter()
                    .any(|p| (p[0] - origin[0]).hypot(p[1] - origin[2]) < self.scatter_spacing)
                {
                    continue;
                }
                let Some(hit) = self.scene.terrain_raycast(
                    origin,
                    [0., -1., 0.],
                    top - low + 2.,
                    Some(root.id),
                )?
                else {
                    continue;
                };
                if hit.normal[1] + 0.00001 < min_normal_y {
                    continue;
                }
                let offset = inverse.vector([dx, hit.position[1] - bottom, dz]);
                let mut copy = root.clone();
                copy.id = first + copies.len() as u64;
                copy.name = self.unique_name(&format!("{} scatter {:02}", root.name, n + 1));
                for (p, d) in copy.transform.position.iter_mut().zip(offset) {
                    *p += d;
                }
                if self.scatter_variation > 0. {
                    let random = |salt: u64| {
                        let mut x = self.scatter_seed
                            ^ root.id.rotate_left(17)
                            ^ (n as u64).wrapping_mul(0x9e3779b97f4a7c15)
                            ^ salt;
                        x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
                        x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
                        ((x ^ (x >> 31)) >> 40) as f32 / 16_777_216.
                    };
                    let scale = 1. + (random(1) * 2. - 1.) * self.scatter_variation;
                    copy.transform.scale = copy.transform.scale.map(|v| v * scale);
                    copy.transform.rotation[1] +=
                        (random(2) * 2. - 1.) * 180. * self.scatter_variation;
                    let parent = if let Some(id) = root.parent {
                        let p = self
                            .scene
                            .objects
                            .iter()
                            .position(|o| o.id == id)
                            .ok_or("Missing parent")?;
                        world[p]
                    } else {
                        Affine::default()
                    };
                    let placed = parent.compose(Affine::from_transform(&copy.transform));
                    let bottom = (0..8)
                        .map(|corner| {
                            placed.point(std::array::from_fn(|a| bounds[(corner >> a) & 1][a]))[1]
                        })
                        .fold(f32::INFINITY, f32::min);
                    let correction = inverse.vector([0., hit.position[1] - bottom, 0.]);
                    for (p, d) in copy.transform.position.iter_mut().zip(correction) {
                        *p += d;
                    }
                }
                if !copy.transform.position.iter().all(|v| v.is_finite()) {
                    return Err("Position overflow".into());
                }
                copies.push(copy);
                occupied.push([origin[0], origin[2]]);
            }
            Ok(copies)
        })();
        match result {
            Ok(copies) if !copies.is_empty() => {
                let count = copies.len();
                let source = self
                    .selected
                    .and_then(|i| self.scene.objects.get(i))
                    .map(|o| o.id);
                let collider = self
                    .scene
                    .box_colliders
                    .iter()
                    .find(|c| Some(c.object) == source)
                    .copied();
                if collider.is_some() && self.scene.box_colliders.len() + count > 4096 {
                    self.status = "Box collider limit reached".into();
                    return;
                }
                self.checkpoint();
                if let Some(filter) = self
                    .scene
                    .box_collision_filters
                    .iter()
                    .find(|f| Some(f.object) == source)
                    .copied()
                {
                    self.scene
                        .box_collision_filters
                        .extend(copies.iter().map(|o| gana_core::BoxCollisionFilter {
                            object: o.id,
                            ..filter
                        }));
                }
                if let Some(collider) = collider {
                    self.scene.box_colliders.extend(copies.iter().map(|o| {
                        gana_core::BoxCollider {
                            object: o.id,
                            ..collider
                        }
                    }));
                }
                self.scene.objects.extend(copies);
                self.status = format!("Scattered {count} objects on terrain");
            }
            Ok(_) => self.status = "No points pass the terrain and scatter rules".into(),
            Err(error) => self.status = error,
        }
    }

    fn terrain_scene(&self, index: usize, field: gana_core::HeightField) -> Result<Scene, String> {
        let old = self
            .scene
            .objects
            .get(index)
            .and_then(|o| o.mesh)
            .ok_or("Select a terrain first")?;
        let asset = MeshAsset::new("Terrain".into(), field.to_mesh()?)?;
        let mut next = self.scene.clone();
        let mesh = next.add_asset(asset)?;
        next.objects[index].mesh = Some(mesh);
        // Keep shared assets and assets used by source links or LOD chains.
        let used = next.objects.iter().any(|o| o.mesh == Some(old))
            || next.asset_sources.iter().any(|s| s.mesh == old)
            || next
                .lod_chains
                .iter()
                .any(|c| c.base == old || c.levels.iter().any(|l| l.mesh == old));
        if !used {
            next.terrains.retain(|t| t.mesh != old);
            next.assets.retain(|a| a.id != old);
        }
        if next.terrain(mesh).is_none() {
            next.terrains.push(gana_core::TerrainAsset { mesh, field });
        }
        Ok(next)
    }

    pub fn set_terrain_layer_texture(&mut self, texture: Option<gana_core::Texture>) {
        let result = (|| -> Result<Option<Scene>, String> {
            let index = self.selected.ok_or("Select a terrain first")?;
            let mesh = self
                .scene
                .objects
                .get(index)
                .and_then(|o| o.mesh)
                .ok_or("Select a terrain first")?;
            let mut field = self
                .scene
                .terrain(mesh)
                .ok_or("Select a terrain first")?
                .clone();
            let layer = self.terrain_paint.unwrap_or(1);
            if field.layer_texture(layer) == texture.as_ref() {
                return Ok(None);
            }
            field.set_layer_texture(layer, texture)?;
            self.terrain_scene(index, field).map(Some)
        })();
        match result {
            Ok(Some(scene)) => {
                self.checkpoint();
                self.scene = scene;
                self.status = "Terrain layer image updated".into();
            }
            Ok(None) => self.status = "Terrain layer unchanged".into(),
            Err(error) => self.status = error,
        }
    }

    pub fn adjust_terrain_tiles(&mut self, increase: bool) {
        let result = (|| -> Result<Option<Scene>, String> {
            let index = self.selected.ok_or("Select a terrain first")?;
            let mesh = self
                .scene
                .objects
                .get(index)
                .and_then(|o| o.mesh)
                .ok_or("Select a terrain first")?;
            let mut field = self
                .scene
                .terrain(mesh)
                .ok_or("Select a terrain first")?
                .clone();
            let current = field.layer_tiles();
            let next = if increase {
                current.saturating_add(1).min(16)
            } else {
                current.saturating_sub(1).max(1)
            };
            if current == next {
                return Ok(None);
            }
            field.set_layer_tiles(next)?;
            self.terrain_scene(index, field).map(Some)
        })();
        match result {
            Ok(Some(scene)) => {
                self.checkpoint();
                self.scene = scene;
                self.status = "Terrain image tiling updated".into();
            }
            Ok(None) => self.status = "Terrain tiling limit reached".into(),
            Err(error) => self.status = error,
        }
    }

    pub fn adjust_terrain_brush(&mut self, factor: f32) {
        if let Some(brush) = &mut self.terrain_brush {
            brush.radius = (brush.radius * factor).clamp(0.01, 10000.);
            self.status = format!("Terrain brush radius {:.1}", brush.radius);
        } else {
            self.status = "Start terrain sculpt first".into();
        }
    }
    /// Bake a small top-facing decal as a child of the selected static mesh.
    /// Copy the first bound base-color texture from the selected mesh for future bakes.
    pub fn use_decal_texture(&mut self) {
        let texture = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .and_then(|o| o.mesh)
            .and_then(|id| self.scene.asset(id))
            .and_then(|asset| {
                asset
                    .mesh
                    .material_textures()
                    .iter()
                    .flatten()
                    .find_map(|&slot| asset.mesh.textures().get(slot as usize))
            })
            .cloned();
        if let Some(texture) = texture {
            self.status = format!("Decal texture {} selected", texture.content_id());
            if self.decal_texture.is_none() {
                self.decal_tint = [1.; 4];
            }
            self.decal_texture = Some(texture);
        } else {
            self.status = "Select a mesh with a base-color texture".into();
        }
    }

    pub fn set_decal_texture(&mut self, texture: gana_core::Texture) {
        if self.decal_texture.is_none() {
            self.decal_tint = [1.; 4];
        }
        self.status = format!("Decal texture {} selected", texture.content_id());
        self.decal_texture = Some(texture);
    }

    pub fn clear_decal_texture(&mut self) {
        self.decal_texture = None;
        self.decal_tint = [0.12, 0.12, 0.12, 1.];
        self.status = "Decal texture cleared".into();
    }

    pub fn reset_decal_tint(&mut self) {
        self.decal_tint = if self.decal_texture.is_some() {
            [1.; 4]
        } else {
            [0.12, 0.12, 0.12, 1.]
        };
        self.status = "Decal tint reset".into();
    }

    pub fn reset_decal_surface(&mut self) {
        self.decal_surface = [0.002, 0.25];
        self.status = "Decal surface settings reset".into();
    }

    fn decal_material(&self) -> Material {
        let mut color = self.decal_tint;
        // Textured decals use the transparent pass even at full material opacity.
        if self.decal_texture.is_some() && color[3] == 1. {
            color[3] = 0.999;
        }
        Material {
            base_color: color,
            ..Default::default()
        }
    }

    pub fn bake_top_decal(&mut self) {
        let result = (|| -> Result<Scene, String> {
            let object = self
                .selected
                .and_then(|i| self.scene.objects.get(i))
                .ok_or("Select an imported mesh first")?;
            let mesh = object
                .mesh
                .and_then(|id| self.scene.asset(id))
                .ok_or("Select an imported mesh first")?;
            let bounds = mesh.mesh.bounds();
            let center: [f32; 3] = std::array::from_fn(|i| (bounds[0][i] + bounds[1][i]) * 0.5);
            let projector = Affine::from_transform(&Transform {
                position: [center[0], bounds[1][1], center[2]],
                rotation: [-90., 0., 0.],
                ..Default::default()
            });
            let settings = gana_core::DecalBakeSettings {
                projector,
                half_size: [
                    ((bounds[1][0] - bounds[0][0]) * 0.25).clamp(0.01, 1.),
                    ((bounds[1][2] - bounds[0][2]) * 0.25).clamp(0.01, 1.),
                    ((bounds[1][1] - bounds[0][1]) * 0.25).clamp(0.05, 1.),
                ],
                min_facing: 0.5,
                surface_offset: self.decal_surface[0],
                triangle_limit: 20_000,
                material: self.decal_material(),
                texture: self.decal_texture.clone(),
            };
            let baked = gana_core::bake_decal(&mesh.mesh, &settings)?;
            let asset = MeshAsset::new("Baked decal".into(), baked)?;
            let mut next = self.scene.clone();
            let id = next.next_id().ok_or("No object IDs available")?;
            let mesh_id = next.add_asset(asset)?;
            next.objects.push(SceneObject {
                id,
                parent: Some(object.id),
                mesh: Some(mesh_id),
                material: None,
                name: self.unique_name("Baked decal"),
                transform: Transform::default(),
            });
            next.world_transforms()?;
            Ok(next)
        })();
        match result {
            Ok(scene) => {
                self.checkpoint();
                self.scene = scene;
                self.selected = Some(self.scene.objects.len() - 1);
                self.reveal_selection();
                self.status = "Top decal baked as child mesh".into();
            }
            Err(error) => self.status = error,
        }
    }

    pub fn toggle_decal_projector(&mut self) {
        self.decal_projector_visible = !self.decal_projector_visible;
        self.status = if self.decal_projector_visible {
            "View decal projector on"
        } else {
            "View decal projector off"
        }
        .into();
    }

    pub fn freeze_decal_projector(&mut self) {
        match self.live_decal_projector() {
            Ok(projector) => {
                self.frozen_decal_projector = Some(projector);
                self.decal_projector_visible = true;
                self.status = "Decal projector frozen".into();
            }
            Err(error) => self.status = error,
        }
    }

    pub fn release_decal_projector(&mut self) {
        self.frozen_decal_projector = None;
        self.status = "Decal projector follows view".into();
    }

    pub fn nudge_decal_projector(&mut self, axis: usize, positive: bool) {
        let Some(projector) = self.frozen_decal_projector.as_mut() else {
            self.status = "Freeze the decal projector first".into();
            return;
        };
        if axis >= 3 {
            self.status = "Invalid projector axis".into();
            return;
        }
        let distance = if positive { 0.1 } else { -0.1 };
        for i in 0..3 {
            projector.translation[i] += projector.basis[axis][i] * distance;
        }
        self.status = "Decal projector moved".into();
    }

    pub fn rotate_decal_projector(&mut self, axis: usize, positive: bool) {
        let Some(projector) = self.frozen_decal_projector.as_mut() else {
            self.status = "Freeze the decal projector first".into();
            return;
        };
        if axis >= 3 {
            self.status = "Invalid projector axis".into();
            return;
        }
        let (sin, cos) = (if positive { 15_f32 } else { -15_f32 })
            .to_radians()
            .sin_cos();
        let a = (axis + 1) % 3;
        let b = (axis + 2) % 3;
        let old_a = projector.basis[a];
        let old_b = projector.basis[b];
        for i in 0..3 {
            projector.basis[a][i] = cos * old_a[i] + sin * old_b[i];
            projector.basis[b][i] = -sin * old_a[i] + cos * old_b[i];
        }
        self.status = "Decal projector rotated".into();
    }

    /// Resolve the same projector for the overlay and the bake.
    pub fn view_decal_projector(&self) -> Result<Affine, String> {
        self.frozen_decal_projector
            .map(Ok)
            .unwrap_or_else(|| self.live_decal_projector())
    }

    fn live_decal_projector(&self) -> Result<Affine, String> {
        let index = self.selected.ok_or("Select an imported mesh first")?;
        let object = self
            .scene
            .objects
            .get(index)
            .ok_or("Select an imported mesh first")?;
        let mesh = object
            .mesh
            .and_then(|id| self.scene.asset(id))
            .ok_or("Select an imported mesh first")?;
        let world = *self
            .scene
            .world_transforms()?
            .get(index)
            .ok_or("Missing object transform")?;
        let inverse = world.inverse().ok_or("Singular mesh transform")?;
        let (right, up, forward) = self.camera.basis();
        let distance = mesh
            .mesh
            .ray_hit(
                inverse.point(self.camera.position.array()),
                inverse.vector(forward.array()),
            )
            .ok_or("Aim the center of the view at the selected mesh")?;
        let center = self.camera.position + forward * distance;
        Ok(Affine {
            basis: [right.array(), up.array(), (forward * -1.).array()],
            translation: center.array(),
        })
    }

    pub fn reset_view_decal_size(&mut self) {
        self.view_decal_size = [1., 1., 0.5];
        self.status = "View decal size reset".into();
    }

    pub fn select_object_parent(&mut self) {
        let parent = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .and_then(|object| object.parent);
        let Some(index) = parent.and_then(|id| self.scene.objects.iter().position(|o| o.id == id))
        else {
            self.status = "Selected object has no parent".into();
            return;
        };
        self.selected = Some(index);
        self.reveal_selection();
        self.status = "Parent object selected".into();
    }

    pub fn bake_frozen_decal(&mut self) {
        if self.frozen_decal_projector.is_none() {
            self.status = "Freeze the decal projector first".into();
            return;
        }
        self.bake_view_decal();
    }

    pub fn bake_view_decal(&mut self) {
        let result = (|| -> Result<Scene, String> {
            let index = self.selected.ok_or("Select an imported mesh first")?;
            let object = self
                .scene
                .objects
                .get(index)
                .ok_or("Select an imported mesh first")?;
            let mesh = object
                .mesh
                .and_then(|id| self.scene.asset(id))
                .ok_or("Select an imported mesh first")?;
            let world = *self
                .scene
                .world_transforms()?
                .get(index)
                .ok_or("Missing object transform")?;
            let projector = self.view_decal_projector()?;
            let settings = gana_core::DecalBakeSettings {
                projector,
                half_size: self.view_decal_size.map(|v| v * 0.5),
                min_facing: self.decal_surface[1],
                surface_offset: self.decal_surface[0],
                triangle_limit: 20_000,
                material: self.decal_material(),
                texture: self.decal_texture.clone(),
            };
            let baked = gana_core::bake_decal_transformed(&mesh.mesh, world, &settings)?;
            let asset = MeshAsset::new("View decal".into(), baked)?;
            let mut next = self.scene.clone();
            let id = next.next_id().ok_or("No object IDs available")?;
            let mesh_id = next.add_asset(asset)?;
            next.objects.push(SceneObject {
                id,
                parent: Some(object.id),
                mesh: Some(mesh_id),
                material: None,
                name: self.unique_name("View decal"),
                transform: Transform::default(),
            });
            next.world_transforms()?;
            Ok(next)
        })();
        match result {
            Ok(scene) => {
                self.checkpoint();
                self.scene = scene;
                self.selected = Some(self.scene.objects.len() - 1);
                self.reveal_selection();
                self.status = "View decal baked as child mesh".into();
            }
            Err(error) => self.status = error,
        }
    }

    pub fn import_asset(&mut self, asset: MeshAsset) {
        self.import_with_source(asset, None);
    }
    pub fn import_mesh_sections(&mut self, assets: Vec<MeshAsset>, path: Option<String>) {
        if assets.is_empty() {
            self.status = "No mesh sections to import".into();
            return;
        }
        let mut next = self.scene.clone();
        let Some(first_id) = next.next_id() else {
            self.status = "No object IDs available".into();
            return;
        };
        let first_object = next.objects.len();
        let count = assets.len();
        let duplicate_sections = path.is_some()
            && assets
                .iter()
                .map(|a| a.id)
                .collect::<std::collections::HashSet<_>>()
                .len()
                != count;
        for (index, asset) in assets.into_iter().enumerate() {
            let Some(id) = first_id.checked_add(index as u64) else {
                self.status = "No object IDs available".into();
                return;
            };
            let name = asset.name.clone();
            let mesh = match next.add_asset(asset) {
                Ok(mesh) => mesh,
                Err(error) => {
                    self.status = error;
                    return;
                }
            };
            if let Some(path) = path.as_ref().filter(|_| !duplicate_sections) {
                let section = gana_core::SourceSection {
                    index: index as u32,
                    count: count as u32,
                };
                if let Err(error) = next.register_source_part(mesh, path.clone(), Some(section)) {
                    self.status = error;
                    return;
                }
            }
            next.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name,
                transform: Transform::default(),
            });
        }
        self.checkpoint();
        self.scene = next;
        self.selected = Some(first_object);
        self.asset_view = false;
        self.project_view = false;
        self.reveal_selection();
        self.focus();
        self.status = if duplicate_sections {
            format!(
                "Imported {count} baked sections; identical meshes cannot be linked independently"
            )
        } else {
            format!("Imported {count} mesh sections")
        };
    }
    pub fn import_with_source(&mut self, asset: MeshAsset, path: Option<String>) {
        let mut next = self.scene.clone();
        match next.add_asset(asset) {
            Ok(id) => {
                if let Some(path) = path {
                    if let Err(error) = next.register_source(id, path) {
                        self.status = error;
                        return;
                    }
                }
                if self.place_in_scene(&mut next, id).is_err() {
                    self.status = "Cannot add another object".into();
                    return;
                }
                self.checkpoint();
                self.scene = next;
                self.selected = Some(self.scene.objects.len() - 1);
                self.asset_view = false;
                self.project_view = false;
                self.status = "Static mesh imported".into();
                self.focus();
            }
            Err(error) => self.status = error,
        }
    }
    pub fn selected_source(&self) -> Option<gana_core::AssetSource> {
        let mesh = self.scene.objects.get(self.selected?)?.mesh?;
        self.scene
            .asset_sources
            .iter()
            .find(|s| s.mesh == mesh)
            .cloned()
    }
    pub fn create_hlod(&mut self) {
        let Some(root) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .map(|o| o.id)
        else {
            self.status = "Select a root object with children first".into();
            return;
        };
        match crate::hlod_preview::group_from_selection(&self.scene, root, 50., &self.hlod_groups) {
            Ok(group) => {
                self.checkpoint();
                self.hlod_groups.push(group);
                self.hlod_dirty = true;
                self.hlod_preview = true;
                self.status = "HLOD group created | save the HLOD document".into();
            }
            Err(error) => self.status = error,
        }
    }

    pub fn bake_hlod(&mut self, simplify: bool) {
        let Some(id) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .map(|o| o.id)
        else {
            self.status = "Select an HLOD member first".into();
            return;
        };
        let Some(index) = self
            .hlod_groups
            .iter()
            .position(|g| g.objects.contains(&id))
        else {
            self.status = "Selection is not in an HLOD group".into();
            return;
        };
        self.bake_hlod_groups(&[index], simplify);
    }

    pub fn bake_all_hlod(&mut self) {
        let indices = (0..self.hlod_groups.len()).collect();
        self.start_hlod_bake(indices);
    }

    pub fn bake_affected_hlod(&mut self, ids: &std::collections::BTreeSet<u64>) {
        let indices: Vec<_> = self
            .hlod_groups
            .iter()
            .enumerate()
            .filter_map(|(i, group)| ids.contains(&group.id).then_some(i))
            .collect();
        if indices.len() != ids.len() {
            self.status = "An affected HLOD group no longer exists".into();
            return;
        }
        self.start_hlod_bake(indices);
    }

    fn start_hlod_bake(&mut self, indices: Vec<usize>) {
        if self.hlod_bake_job.is_some() {
            self.status = "An HLOD bake is already running".into();
            return;
        }
        if self.play.is_some() {
            self.status = "Stop play mode before baking HLOD proxies".into();
            return;
        }
        match crate::hlod_bake_job::BakeJob::start(&self.scene, &self.hlod_groups, indices) {
            Ok(job) => {
                self.hlod_bake_job = Some(job);
                self.status = "Baking HLOD proxies in background".into();
            }
            Err(error) => self.status = error,
        }
    }

    pub fn cancel_hlod_bake(&mut self) {
        if self.hlod_bake_job.take().is_some() {
            self.status = "HLOD bake cancelled; staged results discarded".into();
        } else {
            self.status = "No HLOD bake is running".into();
        }
    }

    pub fn poll_hlod_bake(&mut self) -> bool {
        let Some(job) = self.hlod_bake_job.as_mut() else {
            return false;
        };
        if self.play.is_some() {
            return true;
        }
        let result = match job.poll() {
            Ok(None) => {
                if let Some((completed, total)) = job.take_progress() {
                    self.status = format!("Baking HLOD proxies - {completed}/{total}");
                }
                return true;
            }
            Ok(Some(result)) if job.matches(&self.scene, &self.hlod_groups) => Ok(result),
            Ok(Some(_)) => {
                Err("Scene or HLOD groups changed during baking. Run the bake again".into())
            }
            Err(error) => Err(error),
        };
        self.hlod_bake_job = None;
        match result {
            Ok(result) => self.apply_hlod_bake(result),
            Err(error) => self.status = format!("HLOD bake cancelled: {error}"),
        }
        false
    }

    fn bake_hlod_groups(&mut self, indices: &[usize], simplify: bool) {
        let result = if indices.len() == 1 {
            crate::hlod_bake_job::stage_selected(
                &self.scene,
                &self.hlod_groups,
                indices[0],
                simplify,
            )
        } else {
            Err("Select one HLOD group".into())
        };
        match result {
            Ok(result) => self.apply_hlod_bake(result),
            Err(error) => self.status = format!("HLOD bake cancelled: {error}"),
        }
    }

    fn apply_hlod_bake(&mut self, result: crate::hlod_bake_job::BakeResult) {
        self.checkpoint();
        self.scene = result.scene;
        self.hlod_groups = result.groups;
        self.hlod_dirty = true;
        self.hlod_preview = true;
        self.status = format!(
            "Baked {} HLOD proxies | {} to {} triangles",
            result.count, result.source_triangles, result.result_triangles
        );
    }

    pub fn edit_hlod(&mut self, factor: Option<f32>) {
        let Some(id) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .map(|o| o.id)
        else {
            self.status = "Select an HLOD member first".into();
            return;
        };
        let Some(index) = self
            .hlod_groups
            .iter()
            .position(|g| g.objects.contains(&id))
        else {
            self.status = "Selection is not in an HLOD group".into();
            return;
        };
        let mut groups = self.hlod_groups.clone();
        if let Some(factor) = factor {
            groups[index].min_distance *= factor;
        } else {
            let removed = groups.remove(index);
            for group in &mut groups {
                if group.parent == Some(removed.id) {
                    group.parent = removed.parent;
                }
            }
        }
        match gana_runtime::HlodTree::new(&self.scene, &groups) {
            Ok(_) => {
                self.checkpoint();
                self.hlod_groups = groups;
                self.hlod_dirty = true;
                self.status = "HLOD document changed | save to keep changes".into();
            }
            Err(error) => self.status = error,
        }
    }

    pub fn refresh_hlod(&mut self) {
        let Some(object) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .cloned()
        else {
            self.status = "Select the HLOD root first".into();
            return;
        };
        let Some(index) = self
            .hlod_groups
            .iter()
            .position(|g| g.objects.contains(&object.id) && object.parent.is_none())
        else {
            self.status = "Selection is not an HLOD proxy root".into();
            return;
        };
        self.checkpoint();
        self.hlod_groups[index].transform = object.transform;
        self.hlod_dirty = true;
        self.status = "HLOD proxy transform refreshed | save the document".into();
    }

    pub fn generate_lod(&mut self) {
        let result = (|| -> Result<(Scene, String), String> {
            let base = self
                .selected
                .and_then(|i| self.scene.objects.get(i))
                .and_then(|o| o.mesh)
                .ok_or("Select an imported mesh first")?;
            if self.scene.lod_chains.iter().any(|c| c.base == base) {
                return Err("This mesh already has an LOD chain".into());
            }
            let source = self.scene.asset(base).ok_or("Missing mesh asset")?;
            let (mesh, report) = [16, 8, 4, 2, 1]
                .into_iter()
                .find_map(|cells| source.mesh.generate_lod(cells).ok())
                .ok_or("Could not reduce this mesh safely")?;
            let asset = MeshAsset::new(format!("{} LOD 1", source.name), mesh)?;
            let mut next = self.scene.clone();
            let low = next.add_asset(asset)?;
            next.add_lod_chain(gana_core::LodChain {
                base,
                levels: vec![gana_core::LodLevel {
                    mesh: low,
                    min_distance: 20.,
                }],
            })?;
            Ok((
                next,
                format!(
                    "LOD generated -- {} to {} triangles",
                    report.source_triangles, report.result_triangles
                ),
            ))
        })();
        match result {
            Ok((next, status)) => {
                self.checkpoint();
                self.scene = next;
                self.status = status;
            }
            Err(error) => self.status = error,
        }
    }
    pub fn edit_lod_chain(&mut self, factor: Option<f32>) {
        let Some(base) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .and_then(|o| o.mesh)
        else {
            self.status = "Select an imported mesh first".into();
            return;
        };
        let Some(index) = self.scene.lod_chains.iter().position(|c| c.base == base) else {
            self.status = "This mesh has no LOD chain".into();
            return;
        };
        if let Some(factor) = factor {
            let distances: Vec<_> = self.scene.lod_chains[index]
                .levels
                .iter()
                .map(|l| l.min_distance * factor)
                .collect();
            if distances
                .iter()
                .any(|d| !d.is_finite() || !(0.1..=1_000_000.).contains(d))
            {
                self.status = "LOD distance limit reached".into();
                return;
            }
            self.checkpoint();
            for (level, distance) in self.scene.lod_chains[index]
                .levels
                .iter_mut()
                .zip(distances)
            {
                level.min_distance = distance;
            }
            self.status = "LOD distances updated".into();
        } else {
            self.checkpoint();
            self.scene.lod_chains.remove(index);
            self.status = "LOD chain removed".into();
        }
    }
    pub fn reimport_asset(&mut self, source: u64, asset: MeshAsset, path: String) {
        let mut next = self.scene.clone();
        match next.reimport_source(source, asset, path) {
            Ok(()) => {
                let removed_lods = self.scene.lod_chains.len() > next.lod_chains.len();
                self.checkpoint();
                self.scene = next;
                self.status = if removed_lods {
                    "Source reimported -- rebuild its LOD chain".into()
                } else {
                    "Source reimported".into()
                };
            }
            Err(error) => self.status = error,
        }
    }
    pub fn reimport_mesh_sections(&mut self, source: u64, assets: Vec<MeshAsset>, path: String) {
        let Some(link) = self.scene.asset_sources.iter().find(|s| s.id == source) else {
            self.status = "Missing asset source".into();
            return;
        };
        let meshes: std::collections::HashSet<_> = self
            .scene
            .asset_sources
            .iter()
            .filter(|s| s.path == link.path)
            .map(|s| s.mesh)
            .collect();
        if self
            .hlod_groups
            .iter()
            .any(|g| meshes.contains(&g.proxy_mesh))
        {
            self.status = "Source sections are used as an HLOD proxy".into();
            return;
        }
        let changed = self
            .scene
            .asset_sources
            .iter()
            .filter(|s| s.path == link.path)
            .any(|s| {
                s.section
                    .and_then(|part| assets.get(part.index as usize))
                    .is_some_and(|asset| asset.id != s.mesh)
            });
        let mut next = self.scene.clone();
        match next.reimport_source_sections(source, assets, path) {
            Ok(()) => {
                self.checkpoint();
                self.scene = next;
                if changed && !self.hlod_groups.is_empty() {
                    self.hlod_dirty = true;
                    self.hlod_preview = false;
                }
                self.status = if changed {
                    "Source sections reimported; rebuild affected HLOD proxies and LOD chains"
                } else {
                    "Source sections unchanged"
                }
                .into();
            }
            Err(error) => self.status = error,
        }
    }
    fn place_in_scene(&self, scene: &mut Scene, id: u64) -> Result<(), String> {
        let name = scene.asset(id).ok_or("Missing mesh asset")?.name.clone();
        let object_id = scene.next_id().ok_or("No object IDs available")?;
        scene.objects.push(SceneObject {
            id: object_id,
            parent: None,
            mesh: Some(id),
            material: None,
            name,
            transform: Transform::default(),
        });
        Ok(())
    }
    pub fn place_asset(&mut self, id: u64) {
        let mut next = self.scene.clone();
        match self.place_in_scene(&mut next, id) {
            Ok(()) => {
                self.checkpoint();
                self.scene = next;
                self.selected = Some(self.scene.objects.len() - 1);
                self.asset_view = false;
                self.reveal_selection();
                self.status = "Mesh instance added".into();
            }
            Err(error) => self.status = error,
        }
    }
    pub fn place_prefab(&mut self, prefab: &gana_core::prefab::Prefab, path: String) {
        let mut next = self.scene.clone();
        match prefab.instantiate_linked(&mut next, Transform::default(), path) {
            Ok(root) => {
                self.checkpoint();
                self.scene = next;
                self.selected = self.scene.objects.iter().position(|o| o.id == root);
                self.asset_view = false;
                self.reveal_selection();
                self.status = "Prefab placed".into();
            }
            Err(error) => self.status = error,
        }
    }
    pub fn selected_prefab_link(&self) -> Option<gana_core::prefab::PrefabLink> {
        let id = self.scene.objects.get(self.selected?)?.id;
        self.scene.prefab_link_for(id).cloned()
    }
    pub fn sync_prefab(&mut self, prefab: &gana_core::prefab::Prefab, root: u64, revert: bool) {
        let mut next = self.scene.clone();
        match prefab.sync_linked(&mut next, root, revert) {
            Ok(preserved) => {
                self.checkpoint();
                self.scene = next;
                self.status = if revert {
                    "Prefab overrides reverted".into()
                } else {
                    format!("Prefab synced -- {preserved} overrides kept")
                };
            }
            Err(error) => self.status = error,
        }
    }
    pub fn duplicate(&mut self) {
        let Some(root) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .map(|o| o.id)
        else {
            return;
        };
        let (Ok(indices), Some(first)) = (self.scene.subtree(root), self.scene.next_id()) else {
            return;
        };
        if first.checked_add(indices.len() as u64 - 1).is_none() {
            self.status = "Cannot duplicate this hierarchy".into();
            return;
        }
        let remap: HashMap<_, _> = indices
            .iter()
            .enumerate()
            .map(|(n, &i)| (self.scene.objects[i].id, first + n as u64))
            .collect();
        let colliders: Vec<_> = self
            .scene
            .box_colliders
            .iter()
            .filter_map(|c| {
                remap
                    .get(&c.object)
                    .map(|&object| gana_core::BoxCollider { object, ..*c })
            })
            .collect();
        let filters: Vec<_> = self
            .scene
            .box_collision_filters
            .iter()
            .filter_map(|f| {
                remap
                    .get(&f.object)
                    .map(|&object| gana_core::BoxCollisionFilter { object, ..*f })
            })
            .collect();
        let limits: Vec<_> = self
            .scene
            .box_distance_limits
            .iter()
            .filter_map(|l| {
                Some(gana_core::BoxDistanceLimit {
                    a: *remap.get(&l.a)?,
                    b: *remap.get(&l.b)?,
                    ..*l
                })
            })
            .collect();
        if self.scene.box_distance_limits.len() + limits.len() > 1024 {
            self.status = "Box distance limit reached".into();
            return;
        }
        let particles: Vec<_> = self
            .scene
            .particle_emitters
            .iter()
            .filter_map(|e| {
                remap
                    .get(&e.object)
                    .map(|&object| gana_core::SceneParticleEmitter {
                        object,
                        ..e.clone()
                    })
            })
            .collect();
        let audio: Vec<_> = self
            .scene
            .audio_emitters
            .iter()
            .filter_map(|e| {
                remap.get(&e.object).map(|&object| gana_core::AudioEmitter {
                    object,
                    ..e.clone()
                })
            })
            .collect();
        if self.scene.box_colliders.len() + colliders.len() > 4096 {
            self.status = "Box collider limit reached".into();
            return;
        }
        let mesh_colliders: Vec<_> = self
            .scene
            .mesh_ray_colliders
            .iter()
            .filter_map(|id| remap.get(id).copied())
            .collect();
        if self.scene.mesh_ray_colliders.len() + mesh_colliders.len() > 4096 {
            self.status = "Mesh ray collider limit reached".into();
            return;
        }
        let mut copies = Vec::with_capacity(indices.len());
        for i in indices {
            let mut object = self.scene.objects[i].clone();
            let is_root = object.id == root;
            object.id = remap[&object.id];
            object.parent = object.parent.map(|p| remap.get(&p).copied().unwrap_or(p));
            if is_root {
                object.name = self.unique_name(&object.name);
                object.transform.position[0] += 1.5;
            }
            copies.push(object);
        }
        self.checkpoint();
        let links: Vec<_> = self
            .scene
            .prefab_links
            .iter()
            .filter(|l| l.members.iter().all(|m| remap.contains_key(&m.object)))
            .map(|l| {
                let mut copy = l.clone();
                copy.root = remap[&l.root];
                for member in &mut copy.members {
                    member.object = remap[&member.object];
                }
                copy
            })
            .collect();
        self.selected = Some(self.scene.objects.len());
        self.scene.objects.extend(copies);
        self.scene.box_colliders.extend(colliders);
        self.scene.box_collision_filters.extend(filters);
        self.scene.box_distance_limits.extend(limits);
        self.scene.mesh_ray_colliders.extend(mesh_colliders);
        self.scene.audio_emitters.extend(audio);
        self.scene.particle_emitters.extend(particles);
        self.scene.prefab_links.extend(links);
        self.reveal_selection();
        self.status = "Hierarchy duplicated".into();
    }
    pub fn delete(&mut self) {
        if let Some(i) = self.selected.filter(|i| *i < self.scene.objects.len()) {
            let Ok(indices) = self.scene.subtree(self.scene.objects[i].id) else {
                return;
            };
            let ids: HashSet<_> = indices
                .iter()
                .map(|&index| self.scene.objects[index].id)
                .collect();
            self.checkpoint();
            self.scene.objects.retain(|o| !ids.contains(&o.id));
            self.scene
                .organization
                .objects
                .retain(|id, _| !ids.contains(id));
            self.scene
                .box_colliders
                .retain(|c| !ids.contains(&c.object));
            self.scene
                .box_collision_filters
                .retain(|f| !ids.contains(&f.object));
            self.scene
                .box_distance_limits
                .retain(|l| !ids.contains(&l.a) && !ids.contains(&l.b));
            self.scene.mesh_ray_colliders.retain(|id| !ids.contains(id));
            self.scene
                .audio_emitters
                .retain(|e| !ids.contains(&e.object));
            self.scene.audio_zones.retain(|z| !ids.contains(&z.object));
            self.scene
                .particle_emitters
                .retain(|e| !ids.contains(&e.object));
            Self::prune_audio(&mut self.scene);
            self.scene.prune_prefab_links();
            self.selected = None;
            self.edit = None;
            self.parenting = None;
            self.distance_source = None;
            self.list_scroll = 0;
            self.status = "Hierarchy deleted".into();
        }
    }
    pub fn reveal_selection(&mut self) {
        self.outline_selected = None;
        self.details.asset_mode = false;
        self.details.material_slot = None;
        self.details.project_mode = false;
        self.content_focus = None;
        self.details.query.clear();
        self.dock.visible = true;
        self.dock.inspector_visible = true;
        self.details.scroll = 0;
        if let Some(i) = self.selected.filter(|&i| i < self.scene.objects.len()) {
            let mut cursor = Some(i);
            let mut visited = HashSet::new();
            while let Some(index) = cursor {
                if !visited.insert(index) {
                    break;
                }
                self.outline_collapsed
                    .remove(&crate::scene_outline::Item::Object(index));
                let object = &self.scene.objects[index];
                cursor = object
                    .parent
                    .and_then(|id| self.scene.objects.iter().position(|o| o.id == id));
                if cursor.is_none() {
                    self.outline_collapsed
                        .remove(&crate::scene_outline::Item::Terrain);
                    let mut folder = self.scene.organization.objects.get(&object.id).copied();
                    let mut seen = HashSet::new();
                    while let Some(id) = folder {
                        if !seen.insert(id) {
                            break;
                        }
                        self.outline_collapsed
                            .remove(&crate::scene_outline::Item::Folder(id));
                        folder = self
                            .scene
                            .organization
                            .folders
                            .iter()
                            .find(|f| f.id == id)
                            .and_then(|f| f.parent);
                    }
                }
            }
            self.scroll_to_outline(crate::scene_outline::Item::Object(i));
        }
    }
    pub fn begin_distance_limit(&mut self) {
        let Some(id) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .map(|o| o.id)
        else {
            self.status = "Select a solid box first".into();
            return;
        };
        if !self
            .scene
            .box_colliders
            .iter()
            .any(|c| c.object == id && !c.trigger)
        {
            self.status = "Select a solid box first".into();
            return;
        }
        if self.scene.box_distance_limits.len() >= 1024 {
            self.status = "Box distance limit reached".into();
            return;
        }
        self.distance_source = Some(id);
        self.dock.visible = true;
        self.dock.scene_visible = true;
        self.asset_view = false;
        self.reveal_selection();
        self.status = "Click a second solid box in Scene, or press Esc to cancel".into();
    }

    pub fn finish_distance_limit(&mut self, target: u64) {
        let Some(source) = self.distance_source.take() else {
            return;
        };
        let result = (|| -> Result<Scene, String> {
            let a = self
                .scene
                .objects
                .iter()
                .position(|o| o.id == source)
                .ok_or("Missing source")?;
            let b = self
                .scene
                .objects
                .iter()
                .position(|o| o.id == target)
                .ok_or("Missing target")?;
            let source_box = self
                .scene
                .box_colliders
                .iter()
                .find(|c| c.object == source && !c.trigger)
                .ok_or("Source must be a solid box")?;
            let target_box = self
                .scene
                .box_colliders
                .iter()
                .find(|c| c.object == target && !c.trigger)
                .ok_or("Target must be a solid box")?;
            if source == target {
                return Err("Choose a different box".into());
            }
            if source_box.body.is_none() && target_box.body.is_none() {
                return Err("At least one box must be dynamic".into());
            }
            if self
                .scene
                .box_distance_limits
                .iter()
                .any(|l| (l.a == source && l.b == target) || (l.a == target && l.b == source))
            {
                return Err("These boxes already have a distance limit".into());
            }
            let world = self.scene.world_transforms()?;
            let distance = (0..3)
                .map(|i| (world[a].translation[i] - world[b].translation[i]).powi(2))
                .sum::<f32>()
                .sqrt();
            if !distance.is_finite() || distance > 1e6 {
                return Err("Box centers are too far apart".into());
            }
            let mut next = self.scene.clone();
            next.box_distance_limits.push(gana_core::BoxDistanceLimit {
                a: source,
                b: target,
                min_distance: 0.001,
                max_distance: distance.max(0.001),
            });
            next.validate_box_distance_limits()?;
            Ok(next)
        })();
        match result {
            Ok(next) => {
                self.checkpoint();
                self.scene = next;
                self.status = "Box distance limit added".into();
            }
            Err(error) => self.status = error,
        }
    }

    pub fn remove_distance_limit(&mut self, index: usize) {
        if index < self.scene.box_distance_limits.len() {
            self.checkpoint();
            self.scene.box_distance_limits.remove(index);
            self.status = "Box distance limit removed".into();
        }
    }

    pub fn begin_parent(&mut self) {
        self.parent_keep_local = false;
        self.dock.visible = true;
        self.dock.scene_visible = true;
        if let Some(id) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .map(|o| o.id)
        {
            self.parenting = Some(id);
            self.asset_view = false;
            self.reveal_selection();
            self.status =
                "Click parent in Scene -- world pose stays the same -- Esc to cancel".into();
        }
    }
    pub fn begin_parent_local(&mut self) {
        self.begin_parent();
        if self.parenting.is_some() {
            self.parent_keep_local = true;
            self.status =
                "Click parent in Scene -- local transform stays the same -- Esc to cancel".into();
        }
    }
    pub fn clear_parent_local(&mut self) {
        self.parent_keep_local = true;
        self.apply_parent(None);
    }
    pub fn apply_parent(&mut self, parent: Option<u64>) {
        let Some(child) = self.parenting.take().or_else(|| {
            self.selected
                .and_then(|i| self.scene.objects.get(i))
                .map(|o| o.id)
        }) else {
            return;
        };
        let mut next = self.scene.clone();
        let keep_local = std::mem::take(&mut self.parent_keep_local);
        let result = if keep_local {
            next.reparent(child, parent)
        } else {
            next.reparent_preserving_world(child, parent)
        };
        let result = result.and_then(|()| next.validate_box_colliders());
        match result {
            Ok(()) if next != self.scene => {
                self.checkpoint();
                self.scene = next;
                self.reveal_selection();
                self.status = if parent.is_some() {
                    "Parent set"
                } else {
                    "Parent cleared"
                }
                .into();
            }
            Ok(()) => self.status = "Parent unchanged".into(),
            Err(error) => self.status = error,
        }
    }
    pub fn replace_scene(&mut self, scene: Scene, path: Option<PathBuf>) {
        self.terrain_erosion_job = None;
        self.hlod_bake_job = None;
        self.scene_reimport = None;
        self.scene_reimport_automatic = false;
        self.project_registry.clear_pending_changes();
        self.hlod_groups.clear();
        self.hlod_preview = false;
        self.hlod_dirty = false;
        self.scene = scene;
        self.set_scene_path(path);
        self.selected = None;
        self.point_light_index = None;
        self.spot_light_index = None;
        self.edit = None;
        self.drag = None;
        self.parenting = None;
        self.distance_source = None;
        self.undo.clear();
        self.redo.clear();
        self.dirty = false;
        self.list_scroll = 0;
        self.asset_scroll = 0;
        self.asset_view = false;
    }
    pub fn asset_indices(&self) -> impl Iterator<Item = usize> + '_ {
        let count = if self.project_view {
            self.project_catalog.as_ref().map_or(0, |c| c.assets.len())
        } else {
            self.scene.assets.len()
        };
        let query = self.asset_query.to_lowercase();
        (0..count).filter(move |&i| {
            if query.is_empty() {
                return true;
            }
            let name = if self.project_view {
                self.project_catalog.as_ref().unwrap().assets[i]
                    .relative_path
                    .to_string_lossy()
                    .to_lowercase()
            } else {
                self.scene.assets[i].name.to_lowercase()
            };
            query.split_whitespace().all(|part| name.contains(part))
        })
    }

    pub fn begin_edit(&mut self, field: Field) {
        if let Field::ReflectionProbe(index) = field {
            if let Some(value) = self
                .scene
                .reflection_probe
                .and_then(|p| p.values().get(index).copied())
            {
                self.edit = Some(Edit {
                    field,
                    text: format!("{value:.3}"),
                    replace: true,
                });
            }
            return;
        }
        if let Field::HeightmapOption(i) = field {
            if let Some(text) = self
                .heightmap_import
                .as_ref()
                .and_then(|m| m.options.get(i))
            {
                self.edit = Some(Edit {
                    field,
                    text: text.clone(),
                    replace: true,
                });
            }
            return;
        }
        if let Field::SceneFolderName(id) = field {
            if let Some(folder) = self.scene.organization.folders.iter().find(|f| f.id == id) {
                self.edit = Some(Edit {
                    field,
                    text: folder.name.clone(),
                    replace: true,
                });
            }
            return;
        }
        if field == Field::BrowserSearch {
            self.edit = Some(Edit {
                field,
                text: self.browser.query.clone(),
                replace: true,
            });
            return;
        }
        if field == Field::DetailsSearch {
            self.edit = Some(Edit {
                field,
                text: self.details.query.clone(),
                replace: true,
            });
            return;
        }
        if matches!(field, Field::Vegetation(_) | Field::VegetationSpecies(..)) {
            if let Some(text) = crate::vegetation_fields::value(&self.scene, field) {
                self.edit = Some(Edit {
                    field,
                    text,
                    replace: true,
                });
            }
            return;
        }
        if let Field::DistanceLimit(index, maximum) = field {
            if let Some(limit) = self.scene.box_distance_limits.get(index) {
                let value = if maximum {
                    limit.max_distance
                } else {
                    limit.min_distance
                };
                self.edit = Some(Edit {
                    field,
                    text: value.to_string(),
                    replace: true,
                });
            }
            return;
        }
        if let Field::CollisionFilter(index) = field {
            if let Some(value) = crate::details::collision_filter_value(self, index) {
                self.edit = Some(Edit {
                    field,
                    text: format!("0x{value:08X}"),
                    replace: true,
                });
            }
            return;
        }
        if let Field::Collider(index) = field {
            if let Some(value) = crate::details::collider_value(self, index) {
                self.edit = Some(Edit {
                    field,
                    text: format!("{value:.3}"),
                    replace: true,
                });
            }
            return;
        }
        if matches!(
            field,
            Field::CinematicDuration | Field::CinematicPreviewTime
        ) {
            if self.camera_keys.is_empty() {
                self.status = "Capture or load a camera sequence first".into();
                return;
            }
            let value = if field == Field::CinematicDuration {
                self.cinematic_timeline()
                    .map_or(self.cinematic_time_limit(), |t| t.duration())
            } else {
                self.camera_preview_time
            };
            self.edit = Some(Edit {
                field,
                text: value.to_string(),
                replace: true,
            });
            self.status = "Enter cinematic time in seconds".into();
            return;
        }
        if field == Field::CinematicMarkerSelection {
            if self.cinematic_markers.is_empty() {
                self.status = "Add a cinematic marker first".into();
                return;
            }
            self.edit = Some(Edit {
                field,
                text: (self.cinematic_marker_index.unwrap_or(0) + 1).to_string(),
                replace: true,
            });
            self.status = "Select cinematic marker number".into();
            return;
        }
        if matches!(
            field,
            Field::SelectedCinematicMarkerName | Field::SelectedCinematicMarkerTime
        ) {
            let Some(marker) = self
                .cinematic_marker_index
                .and_then(|i| self.cinematic_markers.get(i))
            else {
                self.status = "Select a cinematic marker first".into();
                return;
            };
            self.edit = Some(Edit {
                field,
                text: if field == Field::SelectedCinematicMarkerName {
                    marker.name.clone()
                } else {
                    marker.time.to_string()
                },
                replace: true,
            });
            self.status = "Edit selected cinematic marker".into();
            return;
        }
        if matches!(
            field,
            Field::CinematicMarkerName | Field::CinematicMarkerTime
        ) {
            let Some(marker) = self.cinematic_markers.last() else {
                self.status = "Add a cinematic marker first".into();
                return;
            };
            self.edit = Some(Edit {
                field,
                text: if field == Field::CinematicMarkerName {
                    marker.name.clone()
                } else {
                    marker.time.to_string()
                },
                replace: true,
            });
            self.status = "Edit cinematic marker (Enter to apply)".into();
            return;
        }
        if let Field::CameraSequence(channel) = field {
            let Some(last) = self.camera_keys.last() else {
                self.status = "Capture or load a camera sequence first".into();
                return;
            };
            let index = self
                .camera_key_index
                .unwrap_or(self.camera_keys.len() - 1)
                .min(self.camera_keys.len() - 1);
            let key = if channel >= 5 {
                &self.camera_keys[index]
            } else {
                last
            };
            let value = match channel {
                0 => self.camera_preview_time.min(key.time),
                2 | 6 => f64::from(key.vertical_fov),
                4 => (index + 1) as f64,
                1 | 5 => key.time,
                3 | 7 => {
                    let mut camera = Camera::default();
                    camera.apply_cinematic_pose(gana_runtime::CinematicPose {
                        position: key.position,
                        rotation: key.rotation,
                        vertical_fov: key.vertical_fov,
                    });
                    f64::from(camera.roll.to_degrees())
                }
                8..=10 => f64::from(key.position[channel - 8]),
                11 | 12 => {
                    let mut camera = Camera::default();
                    camera.apply_cinematic_pose(gana_runtime::CinematicPose {
                        position: key.position,
                        rotation: key.rotation,
                        vertical_fov: key.vertical_fov,
                    });
                    f64::from(
                        if channel == 11 {
                            camera.yaw
                        } else {
                            camera.pitch
                        }
                        .to_degrees(),
                    )
                }
                _ => {
                    self.status = "Invalid camera sequence field".into();
                    return;
                }
            };
            self.edit = Some(Edit {
                field,
                text: value.to_string(),
                replace: true,
            });
            self.status = "Edit camera sequence value (Enter to apply)".into();
            return;
        }
        if let Field::SceneCamera(channel) = field {
            let Some(camera) = self.scene.scene_camera else {
                self.status = "Set a scene camera first".into();
                return;
            };
            let values = [
                camera.position[0],
                camera.position[1],
                camera.position[2],
                camera.yaw.to_degrees(),
                camera.pitch.to_degrees(),
            ];
            if let Some(value) = values.get(channel) {
                self.edit = Some(Edit {
                    field,
                    text: value.to_string(),
                    replace: true,
                });
                self.status = "Edit scene camera value (Enter to apply)".into();
            } else {
                self.status = "Invalid scene camera field".into();
            }
            return;
        }
        if matches!(
            field,
            Field::UiText | Field::UiLocalizationKey | Field::UiImageId | Field::UiValue(_)
        ) {
            self.ui.active = true;
            self.graph.active = false;
        }
        if field == Field::UiImageId {
            if let Some(id) = self.ui.image() {
                self.edit = Some(Edit {
                    field,
                    text: id.to_string(),
                    replace: true,
                });
                self.status = "Edit texture ID (Enter to apply)".into();
            } else {
                self.status = "Select a UI image".into();
            }
            return;
        }
        if let Field::Localization(index) = field {
            let text = match index {
                0 => self.localization_locale.clone(),
                1 => self.localization_key.clone(),
                2 => self.localization_text.clone(),
                3 => self.localization.fallback_locale().to_string(),
                _ => return,
            };
            self.edit = Some(Edit {
                field,
                text,
                replace: true,
            });
            self.status = "Edit localization field".into();
            return;
        }
        if field == Field::UiLocalizationKey {
            let Some(node) = self.ui.selected_node().filter(|n| {
                matches!(
                    n.content,
                    gana_runtime::UiContent::Label(_) | gana_runtime::UiContent::Button(_)
                )
            }) else {
                self.status = "Select a UI label or button".into();
                return;
            };
            self.edit = Some(Edit {
                field,
                text: node.localization_key.clone().unwrap_or_default(),
                replace: true,
            });
            self.status = "Edit UI translation key".into();
            return;
        }
        if field == Field::UiText {
            if let Some(text) = self.ui.text() {
                self.edit = Some(Edit {
                    field,
                    text: text.into(),
                    replace: true,
                });
                self.status = "Edit UI text (Enter to apply)".into();
            } else {
                self.status = "Select a UI label or button".into();
            }
            return;
        }
        if let Field::UiValue(index) = field {
            let text = self.ui.value(index).unwrap_or(0.).to_string();
            self.edit = Some(Edit {
                field,
                text,
                replace: true,
            });
            self.status = "Edit UI value (Enter to apply)".into();
            return;
        }
        if let Field::DecalSurface(channel) = field {
            if let Some(value) = self.decal_surface.get(channel) {
                self.edit = Some(Edit {
                    field,
                    text: value.to_string(),
                    replace: true,
                });
                self.status = "Edit decal surface setting (Enter to apply)".into();
            } else {
                self.status = "Invalid decal surface setting".into();
            }
            return;
        }
        if let Field::DecalTint(channel) = field {
            if let Some(value) = self.decal_tint.get(channel) {
                self.edit = Some(Edit {
                    field,
                    text: value.to_string(),
                    replace: true,
                });
                self.status = "Edit decal tint (Enter to apply)".into();
            } else {
                self.status = "Invalid decal tint channel".into();
            }
            return;
        }
        if let Field::ViewDecalSize(axis) = field {
            if let Some(value) = self.view_decal_size.get(axis) {
                self.edit = Some(Edit {
                    field,
                    text: value.to_string(),
                    replace: true,
                });
                self.status = "Edit view decal size (Enter to apply)".into();
            } else {
                self.status = "Invalid decal dimension".into();
            }
            return;
        }
        if let Field::Particle(channel) = field {
            let Some(index) = self.selected_particle_index() else {
                self.status = "Select an object with particles first".into();
                return;
            };
            let emitter = &self.scene.particle_emitters[index];
            let Some(text) = crate::particle_fields::value(emitter, channel) else {
                self.status = "Invalid particle field".into();
                return;
            };
            self.edit = Some(Edit {
                field,
                text,
                replace: true,
            });
            self.status = "Edit particle value (Enter to apply)".into();
            return;
        }
        if let Field::WaterWave(channel) = field {
            if let Some(value) = self.water_wave_value(channel) {
                self.edit = Some(Edit {
                    field,
                    text: value.to_string(),
                    replace: true,
                });
                self.status = format!(
                    "Edit water wave {} (Enter to apply)",
                    self.current_water_wave_index().unwrap() + 1
                );
            } else {
                self.status = "Select or add a water wave first".into();
            }
            return;
        }
        if let Field::AudioZone(channel) = field {
            let Some(index) = self.selected_zone_index() else {
                self.status = "Select an object with an audio zone first".into();
                return;
            };
            let z = self.scene.audio_zones[index];
            let Some(value) = [z.inner_radius, z.outer_radius, z.wet, z.feedback]
                .get(channel)
                .copied()
            else {
                self.status = "Invalid audio zone field".into();
                return;
            };
            let text = value.to_string();
            self.status = format!("Audio zone value: {text} (Enter to apply)");
            self.edit = Some(Edit {
                field,
                text,
                replace: true,
            });
            return;
        }
        if let Field::Audio(channel) = field {
            let Some(index) = self.selected_audio_index() else {
                self.status = "Select an object with audio first".into();
                return;
            };
            let emitter = &self.scene.audio_emitters[index];
            let Some(value) = [
                emitter.gain,
                emitter.pitch,
                emitter.min_distance,
                emitter.max_distance,
            ]
            .get(channel)
            .copied() else {
                self.status = "Invalid audio field".into();
                return;
            };
            let text = value.to_string();
            self.status = format!("Audio value: {text} (type to replace, Enter to apply)");
            self.edit = Some(Edit {
                field,
                text,
                replace: true,
            });
            return;
        }
        if field == Field::AssetSearch {
            self.edit = Some(Edit {
                field,
                text: self.asset_query.clone(),
                replace: true,
            });
            return;
        }
        if let Field::SpotLight(channel) = field {
            if let Some(value) = self
                .spot_light_index
                .and_then(|i| self.scene.spot_lights.get(i))
                .and_then(|light| light.values().get(channel).copied())
            {
                self.edit = Some(Edit {
                    field,
                    text: format!("{value:.3}"),
                    replace: true,
                });
            }
            return;
        }
        if let Field::PointLight(channel) = field {
            if let Some(value) = self
                .point_light_index
                .and_then(|i| self.scene.point_lights.get(i))
                .and_then(|light| light.values().get(channel).copied())
            {
                self.edit = Some(Edit {
                    field,
                    text: format!("{value:.3}"),
                    replace: true,
                });
            }
            return;
        }
        if let Field::Contact(index) = field {
            if let Some(value) = self.contact_settings.get(index) {
                self.edit = Some(Edit {
                    field,
                    text: format!("{value:.3}"),
                    replace: true,
                });
            }
            return;
        }
        if let Field::PostProcessing(index) = field {
            let post = self.scene.post_processing;
            if let Some(value) = [post.threshold, post.strength, post.render_scale].get(index) {
                self.edit = Some(Edit {
                    field,
                    text: format!("{value:.3}"),
                    replace: true,
                });
            }
            return;
        }
        if let Field::Weather(index) = field {
            if let Some(value) = self.weather_values().get(index) {
                self.edit = Some(Edit {
                    field,
                    text: format!("{value:.3}"),
                    replace: true,
                });
            }
            return;
        }
        if let Field::Fog(index) = field {
            if let Some(value) = self.scene.lighting.fog.values().get(index) {
                self.edit = Some(Edit {
                    field,
                    text: format!("{value:.4}"),
                    replace: true,
                });
            }
            return;
        }
        if field == Field::Environment(7) {
            self.edit = Some(Edit {
                field,
                text: format!("{:.3}", self.scene.lighting.cloud_coverage),
                replace: true,
            });
            return;
        }
        if let Field::Environment(index) = field {
            if let Some(value) = self.scene.lighting.environment.values().get(index) {
                self.edit = Some(Edit {
                    field,
                    text: format!("{value:.3}"),
                    replace: true,
                });
            }
            return;
        }
        if let Field::Lighting(index) = field {
            let mut values = self.scene.lighting.values().to_vec();
            values.push(self.scene.lighting.exposure);
            if let Some(value) = values.get(index) {
                self.edit = Some(Edit {
                    field,
                    text: format!("{value:.3}"),
                    replace: true,
                });
            }
            return;
        }
        if let Some(o) = self.selected.and_then(|i| self.scene.objects.get(i)) {
            let text = match field {
                Field::Name => o.name.clone(),
                Field::Value(g, a) => format!(
                    "{:.3}",
                    [
                        o.transform.position,
                        o.transform.rotation,
                        o.transform.scale
                    ][g][a]
                ),
                Field::Material(channel) => {
                    format!("{:.3}", self.object_material(o).all_factors()[channel])
                }
                Field::AssetSearch
                | Field::BrowserSearch
                | Field::DetailsSearch
                | Field::Collider(_)
                | Field::CollisionFilter(_)
                | Field::DistanceLimit(..)
                | Field::Vegetation(_)
                | Field::VegetationSpecies(..)
                | Field::Lighting(_)
                | Field::Environment(_)
                | Field::ReflectionProbe(_)
                | Field::Fog(_)
                | Field::Weather(_)
                | Field::PostProcessing(_)
                | Field::Contact(_)
                | Field::PointLight(_)
                | Field::SpotLight(_)
                | Field::Audio(_)
                | Field::AudioZone(_)
                | Field::DecalSurface(_)
                | Field::CameraSequence(_)
                | Field::CinematicMarkerName
                | Field::CinematicMarkerTime
                | Field::CinematicDuration
                | Field::CinematicPreviewTime
                | Field::CinematicMarkerSelection
                | Field::SelectedCinematicMarkerName
                | Field::SelectedCinematicMarkerTime
                | Field::SceneCamera(_)
                | Field::DecalTint(_)
                | Field::ViewDecalSize(_)
                | Field::Particle(_)
                | Field::WaterWave(_)
                | Field::Localization(_)
                | Field::UiText
                | Field::UiLocalizationKey
                | Field::UiImageId
                | Field::UiValue(_)
                | Field::SceneFolderName(_)
                | Field::HeightmapOption(_) => unreachable!(),
            };
            self.edit = Some(Edit {
                field,
                text,
                replace: true,
            });
        }
    }
    pub fn object_material(&self, object: &SceneObject) -> Material {
        object
            .material
            .or_else(|| {
                object
                    .mesh
                    .and_then(|id| self.scene.asset(id))
                    .and_then(|asset| asset.mesh.materials().first().copied())
            })
            .unwrap_or_default()
    }
    pub fn set_material_color(&mut self, rgb: [f32; 3]) {
        let Some(index) = self.selected.filter(|&i| i < self.scene.objects.len()) else {
            return;
        };
        let mut material = self.object_material(&self.scene.objects[index]);
        if rgb
            .iter()
            .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
        {
            return;
        }
        if material.base_color[..3] != rgb {
            material.base_color[..3].copy_from_slice(&rgb);
            self.checkpoint();
            self.scene.objects[index].material = Some(material);
            self.status = "Material color updated".into();
        }
    }
    pub fn reset_material(&mut self) {
        if let Some(i) = self
            .selected
            .filter(|&i| self.scene.objects[i].material.is_some())
        {
            self.checkpoint();
            self.scene.objects[i].material = None;
            self.status = "Material override cleared".into();
        }
    }
    pub fn show_post_processing(&mut self) {
        self.show_lighting();
        self.post_view = true;
        self.status = "Post processing".into();
    }
    pub fn set_post_processing(&mut self, post: gana_core::PostProcessing) {
        if post.validate().is_ok() && self.scene.post_processing != post {
            self.checkpoint();
            self.scene.post_processing = post;
            self.status = "Post processing updated".into();
        }
    }
    pub fn set_render_quality(&mut self, quality: gana_core::RenderQuality) {
        self.set_post_processing(self.scene.post_processing.with_quality(quality));
    }
    pub fn set_antialiasing(&mut self, mode: gana_core::Antialiasing) {
        let mut post = self.scene.post_processing;
        post.antialiasing = mode;
        self.set_post_processing(post);
    }
    pub fn toggle_bloom(&mut self) {
        let mut post = self.scene.post_processing;
        post.bloom = !post.bloom;
        self.set_post_processing(post);
    }
    pub fn show_environment(&mut self) {
        self.show_lighting();
        self.environment_view = true;
        self.fog_view = false;
        self.weather_view = false;
        self.status = "Environment lighting".into();
    }

    pub fn add_reflection_probe(&mut self) {
        if self.scene.reflection_probe.is_some() {
            return;
        }
        let mut probe = gana_core::SceneReflectionProbe::default();
        if let Some(camera) = self.scene.scene_camera {
            probe.center = camera.position;
        }
        self.checkpoint();
        self.scene.reflection_probe = Some(probe);
        self.status = "Reflection probe added".into();
    }

    pub fn remove_reflection_probe(&mut self) {
        if self.scene.reflection_probe.is_some() {
            self.checkpoint();
            self.scene.reflection_probe = None;
            self.edit = None;
            self.status = "Reflection probe removed".into();
        }
    }

    pub fn show_weather(&mut self) {
        self.show_environment();
        self.weather_view = true;
        self.weather_key = 0;
        self.status = "Weather timeline".into();
    }

    fn current_weather_key(&self) -> gana_core::WeatherKey {
        self.scene
            .weather
            .as_ref()
            .and_then(|t| t.keys().get(self.weather_key.min(t.keys().len() - 1)))
            .copied()
            .unwrap_or(gana_core::WeatherKey {
                hour: 12.,
                weather: Default::default(),
            })
    }

    pub fn weather_values(&self) -> [f32; 9] {
        let k = self.current_weather_key();
        [
            k.hour,
            k.weather.wind[0],
            k.weather.wind[1],
            k.weather.wind[2],
            k.weather.cloud,
            k.weather.rain,
            k.weather.snow,
            k.weather.wetness,
            k.weather.visibility,
        ]
    }

    fn set_weather_keys(&mut self, keys: Vec<gana_core::WeatherKey>) {
        match gana_core::WeatherTimeline::new(keys) {
            Ok(timeline) => {
                if self.scene.weather.as_ref() != Some(&timeline) {
                    self.checkpoint();
                    self.scene.weather = Some(timeline);
                    self.status = "Weather timeline updated".into();
                }
            }
            Err(error) => self.status = error,
        }
    }

    pub fn weather_action(&mut self, action: usize) {
        let mut keys = self
            .scene
            .weather
            .as_ref()
            .map_or_else(Vec::new, |t| t.keys().to_vec());
        match action {
            0 if !keys.is_empty() => {
                self.weather_key = (self.weather_key + keys.len() - 1) % keys.len()
            }
            1 if !keys.is_empty() => self.weather_key = (self.weather_key + 1) % keys.len(),
            2 => {
                if keys.len() >= 1024 {
                    self.status = "Weather key limit reached".into();
                    return;
                }
                let hour = (0..1440)
                    .map(|m| m as f32 / 60.)
                    .find(|h| keys.iter().all(|k| k.hour != *h));
                if let Some(hour) = hour {
                    let mut key = self.current_weather_key();
                    key.hour = hour;
                    keys.push(key);
                    keys.sort_by(|a, b| a.hour.total_cmp(&b.hour));
                    self.weather_key = keys.iter().position(|k| k.hour == hour).unwrap_or(0);
                    self.set_weather_keys(keys);
                }
            }
            3 if keys.len() > 1 => {
                self.weather_key = self.weather_key.min(keys.len() - 1);
                keys.remove(self.weather_key);
                self.weather_key = self.weather_key.min(keys.len() - 1);
                self.set_weather_keys(keys);
            }
            4 if self.scene.weather.is_some() => {
                self.checkpoint();
                self.scene.weather = None;
                self.weather_key = 0;
                self.status = "Weather timeline disabled".into();
            }
            _ => {}
        }
    }

    pub fn show_fog(&mut self) {
        self.show_environment();
        self.fog_view = true;
        self.status = "Height fog".into();
    }

    pub fn set_fog(&mut self, fog: gana_core::FogSettings) {
        if fog.validate().is_ok() && self.scene.lighting.fog != fog {
            self.checkpoint();
            self.scene.lighting.fog = fog;
            self.status = "Height fog updated".into();
        }
    }
    pub fn toggle_environment_background(&mut self) {
        let mut environment = self.scene.lighting.environment;
        environment.background = !environment.background;
        self.set_environment(environment);
    }
    pub fn environment_preset(&mut self, mut environment: gana_core::EnvironmentLighting) {
        environment.background = self.scene.lighting.environment.background;
        self.set_environment(environment);
    }
    pub fn set_environment(&mut self, environment: gana_core::EnvironmentLighting) {
        if environment.validate().is_ok() && self.scene.lighting.environment != environment {
            self.checkpoint();
            self.scene.lighting.environment = environment;
            self.status = "Environment lighting updated".into();
        }
    }
    pub fn show_lighting(&mut self) {
        self.environment_view = false;
        self.post_view = false;
        self.lighting_view = true;
        self.point_light_index = None;
        self.spot_light_index = None;
        self.material_view = false;
        self.audio_view = false;
        self.water_view = false;
        self.particle_page = None;
        self.edit = None;
        self.status = "Scene lighting".into();
    }
    pub fn add_point_light(&mut self) {
        if self.scene.point_lights.len() >= gana_core::MAX_POINT_LIGHTS {
            self.status = "Scene point light limit reached".into();
            return;
        }
        let mut light = gana_core::PointLight::default();
        if let Some(world) = self
            .selected
            .and_then(|i| self.scene.world_transforms().ok()?.get(i).copied())
        {
            light.position = world.translation;
            light.position[1] += 2.;
        }
        self.checkpoint();
        self.scene.point_lights.push(light);
        self.environment_view = false;
        self.lighting_view = true;
        self.material_view = false;
        self.audio_view = false;
        self.water_view = false;
        self.particle_page = None;
        self.spot_light_index = None;
        self.point_light_index = Some(self.scene.point_lights.len() - 1);
        self.status = "Point light added".into();
    }

    pub fn show_point_lights(&mut self) {
        if self.scene.point_lights.is_empty() {
            self.status = "Add a point light first".into();
            return;
        }
        self.environment_view = false;
        self.lighting_view = true;
        self.material_view = false;
        self.audio_view = false;
        self.water_view = false;
        self.particle_page = None;
        self.spot_light_index = None;
        self.point_light_index =
            Some(self.point_light_index.unwrap_or(0) % self.scene.point_lights.len());
        self.edit = None;
        self.status = "Point lights".into();
    }

    pub fn next_point_light(&mut self) {
        if !self.scene.point_lights.is_empty() {
            self.point_light_index =
                Some((self.point_light_index.map_or(0, |i| i + 1)) % self.scene.point_lights.len());
            self.show_point_lights();
        }
    }

    pub fn delete_point_light(&mut self) {
        if let Some(i) = self
            .point_light_index
            .filter(|&i| i < self.scene.point_lights.len())
        {
            self.checkpoint();
            self.scene.point_lights.remove(i);
            self.scene.organization.remove_light(i, false);
            self.outline_selected = None;
            self.point_light_index = if self.scene.point_lights.is_empty() {
                None
            } else {
                Some(i.min(self.scene.point_lights.len() - 1))
            };
            self.edit = None;
            self.status = "Point light removed".into();
        }
    }

    pub fn add_spot_light(&mut self) {
        if self.scene.spot_lights.len() >= gana_core::MAX_SPOT_LIGHTS {
            self.status = "Scene spot light limit reached".into();
            return;
        }
        let mut light = gana_core::SpotLight::default();
        if let Some(world) = self
            .selected
            .and_then(|i| self.scene.world_transforms().ok()?.get(i).copied())
        {
            light.point.position = world.translation;
            light.point.position[1] += 2.;
        }
        self.checkpoint();
        self.scene.spot_lights.push(light);
        self.spot_light_index = Some(self.scene.spot_lights.len() - 1);
        self.point_light_index = None;
        self.spot_cone_page = false;
        self.environment_view = false;
        self.lighting_view = true;
        self.material_view = false;
        self.audio_view = false;
        self.water_view = false;
        self.particle_page = None;
        self.edit = None;
        self.status = "Spot light added".into();
    }

    pub fn show_spot_lights(&mut self) {
        if self.scene.spot_lights.is_empty() {
            self.status = "Add a spot light first".into();
            return;
        }
        self.spot_light_index =
            Some(self.spot_light_index.unwrap_or(0) % self.scene.spot_lights.len());
        self.point_light_index = None;
        self.environment_view = false;
        self.lighting_view = true;
        self.material_view = false;
        self.audio_view = false;
        self.water_view = false;
        self.particle_page = None;
        self.edit = None;
        self.status = "Spot lights".into();
    }

    pub fn next_spot_light(&mut self) {
        if !self.scene.spot_lights.is_empty() {
            self.spot_light_index =
                Some((self.spot_light_index.map_or(0, |i| i + 1)) % self.scene.spot_lights.len());
            self.show_spot_lights();
        }
    }

    pub fn delete_spot_light(&mut self) {
        if let Some(i) = self
            .spot_light_index
            .filter(|&i| i < self.scene.spot_lights.len())
        {
            self.checkpoint();
            self.scene.spot_lights.remove(i);
            self.scene.organization.remove_light(i, true);
            self.outline_selected = None;
            self.spot_light_index = if self.scene.spot_lights.is_empty() {
                None
            } else {
                Some(i.min(self.scene.spot_lights.len() - 1))
            };
            self.edit = None;
            self.status = "Spot light removed".into();
        }
    }

    pub fn aim_spot_at_selection(&mut self) {
        let Some(index) = self
            .spot_light_index
            .filter(|&i| i < self.scene.spot_lights.len())
        else {
            self.status = "Select a spot light first".into();
            return;
        };
        let Some(world) = self
            .selected
            .and_then(|i| self.scene.world_transforms().ok()?.get(i).copied())
        else {
            self.status = "Select an object to aim at".into();
            return;
        };
        let light = self.scene.spot_lights[index];
        let delta = V3::from(world.translation) - V3::from(light.point.position);
        if delta.length() < 0.0001 {
            self.status = "Light and target are at the same position".into();
            return;
        }
        let direction = delta.unit().array().map(|v| v.clamp(-1., 1.));
        if direction != light.direction {
            self.checkpoint();
            self.scene.spot_lights[index].direction = direction;
        }
        self.status = "Spot light aimed at selection".into();
    }

    pub fn reset_lighting(&mut self) {
        if self.scene.lighting != gana_core::SceneLighting::default() {
            self.checkpoint();
            self.scene.lighting = Default::default();
            self.status = "Scene lighting reset".into();
        }
    }
    pub fn toggle_shadows(&mut self) {
        self.checkpoint();
        self.scene.lighting.shadows = !self.scene.lighting.shadows;
        self.status = if self.scene.lighting.shadows {
            "Scene shadows on"
        } else {
            "Scene shadows off"
        }
        .into();
    }
    pub fn set_shadow_quality(&mut self, quality: gana_core::ShadowQuality) {
        if self.scene.lighting.shadow_quality != quality {
            self.checkpoint();
            self.scene.lighting.shadow_quality = quality;
            self.status = "Shadow quality updated".into();
        }
    }
    pub fn edit_char(&mut self, ch: char) {
        if let Some(edit) = &mut self.edit {
            if ch == '\u{8}' {
                if edit.replace {
                    edit.text.clear();
                    edit.replace = false;
                } else {
                    edit.text.pop();
                }
            } else if !ch.is_control()
                && edit.text.len()
                    < if matches!(
                        edit.field,
                        Field::UiText | Field::UiLocalizationKey | Field::Localization(2)
                    ) {
                        4096
                    } else if edit.field == Field::Localization(1) {
                        1024
                    } else {
                        128
                    }
                && (matches!(edit.field, Field::CollisionFilter(_)) && ch.is_ascii_hexdigit()
                    || matches!(edit.field, Field::CollisionFilter(_)) && matches!(ch, 'x' | 'X')
                    || matches!(
                        edit.field,
                        Field::Name
                            | Field::SceneFolderName(_)
                            | Field::AssetSearch
                            | Field::BrowserSearch
                            | Field::DetailsSearch
                            | Field::UiText
                            | Field::UiLocalizationKey
                            | Field::Localization(_)
                            | Field::CinematicMarkerName
                            | Field::SelectedCinematicMarkerName
                    )
                    || "0123456789.-+eE".contains(ch))
            {
                if edit.replace {
                    edit.text.clear();
                    edit.replace = false;
                }
                edit.text.push(ch);
            }
            if matches!(edit.field, Field::Audio(_) | Field::AudioZone(_)) {
                self.status = format!("Audio value: {} (Enter to apply)", edit.text);
            }
        }
    }
    pub fn commit_edit(&mut self) {
        let Some(edit) = self.edit.take() else { return };
        if let Field::HeightmapOption(i) = edit.field {
            if let Some(import) = self.heightmap_import.as_mut() {
                if let Some(option) = import.options.get_mut(i) {
                    *option = edit.text;
                }
                import.error = None;
            }
            return;
        }
        if let Field::SceneFolderName(id) = edit.field {
            if !gana_core::SceneOrganization::valid_name(&edit.text) {
                self.status = "Folder name must contain 1 to 128 bytes".into();
            } else if self
                .scene
                .organization
                .folders
                .iter()
                .any(|f| f.id == id && f.name != edit.text)
            {
                self.checkpoint();
                if let Some(folder) = self
                    .scene
                    .organization
                    .folders
                    .iter_mut()
                    .find(|f| f.id == id)
                {
                    folder.name = edit.text;
                }
                self.status = "Scene folder renamed".into();
            }
            return;
        }
        if edit.field == Field::BrowserSearch {
            self.browser.query = edit.text;
            self.browser.scroll = 0;
            return;
        }
        if edit.field == Field::DetailsSearch {
            self.details.query = edit.text;
            self.details.scroll = 0;
            return;
        }
        if matches!(
            edit.field,
            Field::Vegetation(_) | Field::VegetationSpecies(..)
        ) {
            match crate::vegetation_fields::apply(&self.scene, edit.field, &edit.text) {
                Ok(next) if next != self.scene => {
                    self.checkpoint();
                    self.scene = next;
                    self.status = "Vegetation profile updated".into();
                }
                Ok(_) => {}
                Err(error) => self.status = error,
            }
            return;
        }
        if let Field::DistanceLimit(index, maximum) = edit.field {
            let Ok(value) = edit.text.parse::<f32>() else {
                self.status = "Invalid distance".into();
                return;
            };
            let mut next = self.scene.clone();
            let Some(limit) = next.box_distance_limits.get_mut(index) else {
                return;
            };
            if maximum {
                limit.max_distance = value;
            } else {
                limit.min_distance = value;
            }
            match next.validate_box_distance_limits() {
                Ok(()) if next != self.scene => {
                    self.checkpoint();
                    self.scene = next;
                    self.status = "Box distance limit updated".into();
                }
                Ok(()) => {}
                Err(error) => self.status = error,
            }
            return;
        }
        if let Field::CollisionFilter(index) = edit.field {
            crate::details::set_collision_filter(self, index, &edit.text);
            return;
        }
        if let Field::Collider(index) = edit.field {
            crate::details::set_collider(self, index, &edit.text);
            return;
        }
        let cinematic_limit = self.cinematic_time_limit();
        if matches!(
            edit.field,
            Field::CinematicDuration | Field::CinematicPreviewTime
        ) {
            let Ok(value) = edit.text.parse::<f64>() else {
                self.status = "Invalid cinematic time".into();
                return;
            };
            if edit.field == Field::CinematicPreviewTime {
                self.preview_cinematic_at(value);
            } else if !value.is_finite()
                || value <= 0.
                || self.camera_keys.last().is_none_or(|key| value < key.time)
                || self
                    .cinematic_markers
                    .iter()
                    .any(|marker| marker.time > value)
            {
                self.status = "Duration must cover all camera keys and markers".into();
            } else {
                self.cinematic_duration = value;
                self.camera_preview_time = self.camera_preview_time.min(value);
                self.status = format!("Cinematic duration | {value:.2}s");
            }
            return;
        }
        if edit.field == Field::CinematicMarkerSelection {
            let index = edit
                .text
                .parse::<usize>()
                .ok()
                .filter(|&n| n > 0 && n <= self.cinematic_markers.len());
            if let Some(index) = index {
                self.cinematic_marker_index = Some(index - 1);
                self.status = format!("Cinematic marker selected | {index}");
            } else {
                self.status = "Invalid cinematic marker number".into();
            }
            return;
        }
        if matches!(
            edit.field,
            Field::SelectedCinematicMarkerName | Field::SelectedCinematicMarkerTime
        ) {
            let Some(marker) = self
                .cinematic_marker_index
                .and_then(|i| self.cinematic_markers.get_mut(i))
            else {
                self.status = "Select a cinematic marker first".into();
                return;
            };
            if edit.field == Field::SelectedCinematicMarkerName {
                if edit.text.trim().is_empty() || edit.text.len() > 4096 {
                    self.status = "Invalid cinematic marker name".into();
                    return;
                }
                marker.name = edit.text;
            } else {
                let limit = cinematic_limit;
                let Ok(time) = edit.text.parse::<f64>() else {
                    self.status = "Invalid cinematic marker time".into();
                    return;
                };
                if !time.is_finite() || time < 0. || time > limit {
                    self.status = "Cinematic marker time is outside the camera sequence".into();
                    return;
                }
                marker.time = time;
            }
            self.status = "Selected cinematic marker updated".into();
            return;
        }
        if matches!(
            edit.field,
            Field::CinematicMarkerName | Field::CinematicMarkerTime
        ) {
            let Some(marker) = self.cinematic_markers.last_mut() else {
                self.status = "Add a cinematic marker first".into();
                return;
            };
            if edit.field == Field::CinematicMarkerName {
                if edit.text.trim().is_empty() || edit.text.len() > 4096 {
                    self.status = "Invalid cinematic marker name".into();
                    return;
                }
                marker.name = edit.text;
            } else {
                let limit = cinematic_limit;
                let Ok(time) = edit.text.parse::<f64>() else {
                    self.status = "Invalid cinematic marker time".into();
                    return;
                };
                if !time.is_finite() || time < 0. || time > limit {
                    self.status = "Cinematic marker time is outside the camera sequence".into();
                    return;
                }
                marker.time = time;
            }
            self.status = "Cinematic marker updated".into();
            return;
        }
        if let Field::CameraSequence(channel) = edit.field {
            let Ok(value) = edit.text.parse::<f64>() else {
                self.status = "Invalid camera sequence value".into();
                return;
            };
            if channel == 0 {
                self.preview_camera_sequence_at(value);
                return;
            }
            if channel == 4 {
                if !value.is_finite()
                    || value.fract() != 0.
                    || value < 1.
                    || value > self.camera_keys.len() as f64
                {
                    self.status = "Invalid camera key number".into();
                    return;
                }
                let index = value as usize - 1;
                self.camera_key_index = Some(index);
                self.preview_camera_sequence_at(self.camera_keys[index].time);
                self.status = format!("Camera key selected | {}", index + 1);
                return;
            }
            let mut keys = self.camera_keys.clone();
            if keys.is_empty() {
                self.status = "Capture or load a camera sequence first".into();
                return;
            }
            let index = if channel >= 5 {
                self.camera_key_index
                    .unwrap_or(keys.len() - 1)
                    .min(keys.len() - 1)
            } else {
                keys.len() - 1
            };
            let channel = if channel >= 5 { channel - 4 } else { channel };
            let last = keys.len() - 1;
            let key = &mut keys[index];
            match channel {
                1 if index != last
                    || self
                        .cinematic_markers
                        .iter()
                        .all(|marker| marker.time <= value.max(self.cinematic_duration)) =>
                {
                    key.time = value
                }
                1 => {
                    self.status = "Camera key cannot precede a cinematic marker".into();
                    return;
                }
                2 => key.vertical_fov = value as f32,
                3 if value.is_finite() && (-180. ..=180.).contains(&value) => {
                    let mut camera = Camera::default();
                    camera.apply_cinematic_pose(gana_runtime::CinematicPose {
                        position: key.position,
                        rotation: key.rotation,
                        vertical_fov: key.vertical_fov,
                    });
                    camera.roll = (value as f32).to_radians();
                    match camera.rotation() {
                        Ok(rotation) => key.rotation = rotation,
                        Err(error) => {
                            self.status = error;
                            return;
                        }
                    }
                }
                4..=6 => key.position[channel - 4] = value as f32,
                7 | 8
                    if value.is_finite()
                        && (if channel == 7 {
                            -180. ..=180.
                        } else {
                            -90. ..=90.
                        })
                        .contains(&value) =>
                {
                    let mut camera = Camera::default();
                    camera.apply_cinematic_pose(gana_runtime::CinematicPose {
                        position: key.position,
                        rotation: key.rotation,
                        vertical_fov: key.vertical_fov,
                    });
                    if channel == 7 {
                        camera.yaw = (value as f32).to_radians();
                    } else {
                        camera.pitch = (value as f32).to_radians();
                    }
                    match camera.rotation() {
                        Ok(rotation) => key.rotation = rotation,
                        Err(error) => {
                            self.status = error;
                            return;
                        }
                    }
                }
                _ => {
                    self.status = "Invalid camera sequence field".into();
                    return;
                }
            }
            match gana_runtime::CameraSequence::new(keys, self.camera_interpolation) {
                Ok(sequence) => {
                    self.camera_keys = sequence.keys().to_vec();
                    self.camera_preview_time = self.camera_preview_time.min(sequence.duration());
                    self.status = "Camera sequence key updated".into();
                }
                Err(error) => self.status = error,
            }
            return;
        }
        if let Field::SceneCamera(channel) = edit.field {
            let Some(mut camera) = self.scene.scene_camera else {
                self.status = "Set a scene camera first".into();
                return;
            };
            let Ok(value) = edit.text.parse::<f32>() else {
                self.status = "Invalid scene camera value".into();
                return;
            };
            match channel {
                0..=2 => camera.position[channel] = value,
                3 => camera.yaw = value.to_radians(),
                4 => camera.pitch = value.to_radians(),
                _ => {
                    self.status = "Invalid scene camera field".into();
                    return;
                }
            }
            if let Err(error) = camera.validate() {
                self.status = error;
                return;
            }
            if self.scene.scene_camera != Some(camera) {
                self.checkpoint();
                self.scene.scene_camera = Some(camera);
            }
            self.status = "Scene camera updated".into();
            return;
        }
        if edit.field == Field::UiImageId {
            self.status = match edit
                .text
                .parse::<u64>()
                .map_err(|_| "Invalid texture ID".to_string())
                .and_then(|id| self.ui.set_image(id))
            {
                Ok(()) => "UI image updated".into(),
                Err(error) => error,
            };
            return;
        }
        if let Field::Localization(index) = edit.field {
            let result = match index {
                0 => gana_runtime::LocalizationCatalog::new(&edit.text)
                    .map(|_| self.localization_locale = edit.text),
                1 if edit.text.len() <= 1024 => {
                    self.localization_key = edit.text;
                    Ok(())
                }
                2 => {
                    self.localization_text = edit.text;
                    Ok(())
                }
                3 => self.localization.set_fallback(&edit.text),
                _ => Err("Invalid localization field".into()),
            };
            self.status = match result {
                Ok(()) => "Localization field updated".into(),
                Err(error) => error,
            };
            return;
        }
        if edit.field == Field::UiLocalizationKey {
            let key = if edit.text.is_empty() {
                None
            } else {
                Some(edit.text)
            };
            self.status = match self.ui.set_localization_key(key) {
                Ok(()) => "UI translation key updated".into(),
                Err(error) => error,
            };
            return;
        }
        if edit.field == Field::UiText {
            self.status = match self.ui.set_text(edit.text) {
                Ok(()) => "UI text updated".into(),
                Err(error) => error,
            };
            return;
        }
        if let Field::UiValue(index) = edit.field {
            self.status = match edit
                .text
                .parse::<f32>()
                .map_err(|_| "Invalid UI value".to_string())
                .and_then(|value| self.ui.set_value(index, value))
            {
                Ok(()) => "UI value updated".into(),
                Err(error) => error,
            };
            return;
        }
        if let Field::DecalSurface(channel) = edit.field {
            match edit.text.parse::<f32>() {
                Ok(value)
                    if value.is_finite()
                        && ((channel == 0 && (0. ..=0.1).contains(&value))
                            || (channel == 1 && (-1. ..=1.).contains(&value))) =>
                {
                    self.decal_surface[channel] = value;
                    self.status = "Decal surface setting updated".into();
                }
                _ => self.status = "Offset must be 0 to 0.1 and facing must be -1 to 1".into(),
            }
            return;
        }
        if let Field::DecalTint(channel) = edit.field {
            match edit.text.parse::<f32>() {
                Ok(value) if value.is_finite() && (0. ..=1.).contains(&value) && channel < 4 => {
                    self.decal_tint[channel] = value;
                    self.status = "Decal tint updated".into();
                }
                _ => self.status = "Decal tint must be between 0 and 1".into(),
            }
            return;
        }
        if let Field::ViewDecalSize(axis) = edit.field {
            match edit.text.parse::<f32>() {
                Ok(value) if value.is_finite() && (0.01..=1000.).contains(&value) && axis < 3 => {
                    self.view_decal_size[axis] = value;
                    self.status = "View decal size updated".into();
                }
                _ => self.status = "Decal dimensions must be between 0.01 and 1000".into(),
            }
            return;
        }
        if let Field::WaterWave(channel) = edit.field {
            self.status = match edit
                .text
                .parse::<f32>()
                .map_err(|_| "Invalid water wave value".to_string())
                .and_then(|value| self.set_water_wave_value(channel, value))
            {
                Ok(()) => "Water wave updated".into(),
                Err(error) => error,
            };
            return;
        }
        if let Field::Particle(channel) = edit.field {
            let Some(index) = self.selected_particle_index() else {
                return;
            };
            let mut next = self.scene.particle_emitters[index].clone();
            let result = crate::particle_fields::apply(&mut next, channel, &edit.text);
            match result {
                Ok(()) if next != self.scene.particle_emitters[index] => {
                    self.checkpoint();
                    self.scene.particle_emitters[index] = next;
                    self.status = "Particle settings updated".into();
                }
                Ok(()) => {}
                Err(error) => self.status = error,
            }
            return;
        }
        if let Field::AudioZone(channel) = edit.field {
            let Some(index) = self.selected_zone_index() else {
                return;
            };
            let mut zone = self.scene.audio_zones[index];
            let result = edit
                .text
                .parse::<f32>()
                .map_err(|_| "Invalid audio zone value".to_string())
                .and_then(|value| {
                    let field = match channel {
                        0 => &mut zone.inner_radius,
                        1 => &mut zone.outer_radius,
                        2 => &mut zone.wet,
                        3 => &mut zone.feedback,
                        _ => return Err("Invalid audio zone field".into()),
                    };
                    *field = value;
                    zone.validate()
                });
            match result {
                Ok(()) if zone != self.scene.audio_zones[index] => {
                    self.checkpoint();
                    self.scene.audio_zones[index] = zone;
                    self.status = "Audio zone updated".into();
                }
                Ok(()) => {}
                Err(error) => self.status = error,
            }
            return;
        }
        if let Field::Audio(channel) = edit.field {
            let Some(index) = self.selected_audio_index() else {
                return;
            };
            let mut emitter = self.scene.audio_emitters[index].clone();
            let result = edit
                .text
                .parse::<f32>()
                .map_err(|_| "Invalid audio value".to_string())
                .and_then(|value| {
                    let field = match channel {
                        0 => &mut emitter.gain,
                        1 => &mut emitter.pitch,
                        2 => &mut emitter.min_distance,
                        3 => &mut emitter.max_distance,
                        _ => return Err("Invalid audio field".into()),
                    };
                    *field = value;
                    emitter.validate()
                });
            match result {
                Ok(()) if emitter != self.scene.audio_emitters[index] => {
                    self.checkpoint();
                    self.scene.audio_emitters[index] = emitter;
                    self.status = "Audio settings updated".into();
                }
                Ok(()) => {}
                Err(error) => self.status = error,
            }
            return;
        }
        if edit.field == Field::AssetSearch {
            self.asset_query = edit.text.trim().to_owned();
            self.asset_scroll = 0;
            self.status = "Asset search updated".into();
            return;
        }
        if let Field::SpotLight(channel) = edit.field {
            let Some(i) = self
                .spot_light_index
                .filter(|&i| i < self.scene.spot_lights.len())
            else {
                return;
            };
            let mut values = self.scene.spot_lights[i].values();
            let result = edit
                .text
                .parse::<f32>()
                .map_err(|_| "Invalid spot light value".to_string())
                .and_then(|value| {
                    *values.get_mut(channel).ok_or("Invalid spot light field")? = value;
                    gana_core::SpotLight::from_values(values)
                });
            match result {
                Ok(light) if light != self.scene.spot_lights[i] => {
                    self.checkpoint();
                    self.scene.spot_lights[i] = light;
                    self.status = "Spot light updated".into();
                }
                Ok(_) => {}
                Err(error) => self.status = error,
            }
            return;
        }
        if let Field::PointLight(channel) = edit.field {
            let Some(i) = self
                .point_light_index
                .filter(|&i| i < self.scene.point_lights.len())
            else {
                return;
            };
            let mut values = self.scene.point_lights[i].values();
            let result = edit
                .text
                .parse::<f32>()
                .map_err(|_| "Invalid point light value".to_string())
                .and_then(|value| {
                    *values.get_mut(channel).ok_or("Invalid point light field")? = value;
                    gana_core::PointLight::from_values(values)
                });
            match result {
                Ok(light) if light != self.scene.point_lights[i] => {
                    self.checkpoint();
                    self.scene.point_lights[i] = light;
                    self.status = "Point light updated".into();
                }
                Ok(_) => {}
                Err(error) => self.status = error,
            }
            return;
        }
        if let Field::Contact(index) = edit.field {
            let result = edit
                .text
                .parse::<f32>()
                .map_err(|_| "Invalid contact shading value".to_string())
                .and_then(|value| self.set_contact_setting(index, value));
            if let Err(error) = result {
                self.status = error;
            }
            return;
        }
        if let Field::PostProcessing(index) = edit.field {
            let mut post = self.scene.post_processing;
            let result = edit
                .text
                .parse::<f32>()
                .map_err(|_| "Invalid bloom value".to_string())
                .and_then(|value| {
                    match index {
                        0 => post.threshold = value,
                        1 => post.strength = value,
                        2 => post.render_scale = value,
                        _ => return Err("Invalid bloom field".into()),
                    }
                    post.validate()
                });
            match result {
                Ok(()) => self.set_post_processing(post),
                Err(error) => self.status = error,
            }
            return;
        }
        if let Field::Weather(index) = edit.field {
            let mut values = self.weather_values();
            let result = edit
                .text
                .parse::<f32>()
                .map_err(|_| "Invalid weather value".to_string())
                .and_then(|value| {
                    *values.get_mut(index).ok_or("Invalid weather field")? = value;
                    let key = gana_core::WeatherKey {
                        hour: values[0],
                        weather: gana_core::Weather {
                            wind: [values[1], values[2], values[3]],
                            cloud: values[4],
                            rain: values[5],
                            snow: values[6],
                            wetness: values[7],
                            visibility: values[8],
                        },
                    };
                    let mut keys = self
                        .scene
                        .weather
                        .as_ref()
                        .map_or_else(Vec::new, |t| t.keys().to_vec());
                    if keys.is_empty() {
                        keys.push(key);
                    } else {
                        let index = self.weather_key.min(keys.len() - 1);
                        keys[index] = key;
                    }
                    let timeline = gana_core::WeatherTimeline::new(keys)?;
                    let selected = timeline
                        .keys()
                        .iter()
                        .position(|k| k.hour == key.hour)
                        .unwrap_or(0);
                    Ok((timeline, selected))
                });
            match result {
                Ok((timeline, selected)) => {
                    self.weather_key = selected;
                    self.set_weather_keys(timeline.keys().to_vec());
                }
                Err(error) => self.status = error,
            }
            return;
        }
        if let Field::Fog(index) = edit.field {
            let mut values = self.scene.lighting.fog.values();
            let result = edit
                .text
                .parse::<f32>()
                .map_err(|_| "Invalid fog value".to_string())
                .and_then(|value| {
                    *values.get_mut(index).ok_or("Invalid fog field")? = value;
                    gana_core::FogSettings::from_values(values)
                });
            match result {
                Ok(fog) => self.set_fog(fog),
                Err(error) => self.status = error,
            }
            return;
        }
        if let Field::ReflectionProbe(index) = edit.field {
            if let Some(probe) = self.scene.reflection_probe {
                let mut values = probe.values();
                let result = edit
                    .text
                    .parse::<f32>()
                    .map_err(|_| "Invalid reflection probe value".to_string())
                    .and_then(|value| {
                        *values
                            .get_mut(index)
                            .ok_or("Invalid reflection probe field")? = value;
                        gana_core::SceneReflectionProbe::from_values(values)
                    });
                match result {
                    Ok(updated) if updated != probe => {
                        self.checkpoint();
                        self.scene.reflection_probe = Some(updated);
                        self.status = "Reflection probe updated".into();
                    }
                    Ok(_) => {}
                    Err(error) => self.status = error,
                }
            }
            return;
        }
        if edit.field == Field::Environment(7) {
            match edit.text.parse::<f32>() {
                Ok(value) if (0.0..=1.0).contains(&value) => {
                    if self.scene.lighting.cloud_coverage != value {
                        self.checkpoint();
                        self.scene.lighting.cloud_coverage = value;
                        self.status = "Cloud coverage updated".into();
                    }
                }
                _ => self.status = "Cloud coverage must be between 0 and 1".into(),
            }
            return;
        }
        if let Field::Environment(index) = edit.field {
            let mut values = self.scene.lighting.environment.values();
            let result = edit
                .text
                .parse::<f32>()
                .map_err(|_| "Invalid environment value".to_string())
                .and_then(|value| {
                    *values.get_mut(index).ok_or("Invalid environment field")? = value;
                    let mut environment = gana_core::EnvironmentLighting::from_values(values)?;
                    environment.background = self.scene.lighting.environment.background;
                    Ok(environment)
                });
            match result {
                Ok(environment) => self.set_environment(environment),
                Err(error) => self.status = error,
            }
            return;
        }
        if let Field::Lighting(index) = edit.field {
            let mut values = self.scene.lighting.values();
            let result = edit
                .text
                .parse::<f32>()
                .map_err(|_| "Invalid light value".to_string())
                .and_then(|value| {
                    let mut light = if index == 5 {
                        let mut light = self.scene.lighting;
                        light.exposure = value;
                        light.validate()?;
                        light
                    } else {
                        *values.get_mut(index).ok_or("Invalid light field")? = value;
                        let mut light = gana_core::SceneLighting::from_values(values)?;
                        light.exposure = self.scene.lighting.exposure;
                        light
                    };
                    light.environment = self.scene.lighting.environment;
                    light.shadows = self.scene.lighting.shadows;
                    light.shadow_quality = self.scene.lighting.shadow_quality;
                    Ok(light)
                });
            match result {
                Ok(light) if light != self.scene.lighting => {
                    self.checkpoint();
                    self.scene.lighting = light;
                    self.status = "Scene lighting updated".into();
                }
                Ok(_) => {}
                Err(error) => self.status = error,
            }
            return;
        }
        let Some(i) = self.selected.filter(|i| *i < self.scene.objects.len()) else {
            return;
        };
        match edit.field {
            Field::Name if !edit.text.trim().is_empty() => {
                if self.scene.objects[i].name != edit.text {
                    self.checkpoint();
                    self.scene.objects[i].name = edit.text;
                }
            }
            Field::Value(g, a) => match edit.text.parse::<f32>() {
                Ok(v) if v.is_finite() && (g != 2 || (0.001..=10_000.).contains(&v)) => {
                    let t = &self.scene.objects[i].transform;
                    if [t.position, t.rotation, t.scale][g][a] != v {
                        let mut next = self.scene.clone();
                        let t = &mut next.objects[i].transform;
                        match g {
                            0 => t.position[a] = v,
                            1 => t.rotation[a] = v,
                            _ => t.scale[a] = v,
                        }
                        match next
                            .world_transforms()
                            .and_then(|_| next.validate_box_colliders())
                        {
                            Ok(_) => {
                                self.checkpoint();
                                self.scene = next;
                            }
                            Err(error) => self.status = error,
                        }
                    }
                }
                _ => self.status = "Invalid value".into(),
            },
            Field::Material(channel) => {
                let mut factors = self.object_material(&self.scene.objects[i]).all_factors();
                match edit.text.parse::<f32>() {
                    Ok(value) if value.is_finite() && (0.0..=1.0).contains(&value) => {
                        if factors[channel] != value {
                            factors[channel] = value;
                            if let Ok(material) = Material::from_all_factors(factors) {
                                self.checkpoint();
                                self.scene.objects[i].material = Some(material);
                                self.status = "Material override updated".into();
                            }
                        }
                    }
                    _ => self.status = "Material factors must be between 0 and 1".into(),
                }
            }
            _ => self.status = "Name cannot be empty".into(),
        }
    }
    fn selected_local_light(&self) -> Option<(usize, bool, gana_core::PointLight)> {
        if !self.lighting_view {
            return None;
        }
        if let Some(i) = self.spot_light_index {
            return self
                .scene
                .spot_lights
                .get(i)
                .map(|light| (i, true, light.point));
        }
        let i = self.point_light_index?;
        self.scene
            .point_lights
            .get(i)
            .map(|light| (i, false, *light))
    }

    pub fn gizmo(&self, w: f32, h: f32) -> Option<Gizmo> {
        if self.lighting_view {
            if let Some((_, _, light)) = self.selected_local_light() {
                return self.gizmo_at(
                    Affine {
                        translation: light.position,
                        ..Affine::default()
                    },
                    w,
                    h,
                );
            }
            return None;
        }
        let world = self.scene.world_transforms().ok()?;
        self.gizmo_at(*world.get(self.selected?)?, w, h)
    }
    pub fn gizmo_at(&self, world: Affine, w: f32, h: f32) -> Option<Gizmo> {
        let p = V3::from(world.translation);
        let center = self.camera.project(p, w, h)?;
        let size = ((p - self.camera.position).length() * 0.14).clamp(0.35, 1000.);
        let mut ends = [center; 3];
        for a in 0..3 {
            let axis = if self.lighting_view || self.mode == Mode::Move {
                AXES[a]
            } else {
                V3::from(world.basis[a]).unit()
            };
            ends[a] = self.camera.project(p + axis * size, w, h)?;
        }
        Some((center, ends))
    }
    pub fn point_radius_handle(&self, w: f32, h: f32) -> Option<((f32, f32), (f32, f32))> {
        if !self.lighting_view {
            return None;
        }
        let (_, _, light) = self.selected_local_light()?;
        let center = V3::from(light.position);
        let (right, _, _) = self.camera.basis();
        let origin = self.camera.project(center, w, h)?;
        let edge = self.camera.project(center + right * light.radius, w, h)?;
        if !(0. ..w).contains(&origin.0) || !(0. ..h).contains(&origin.1) {
            return None;
        }
        let right_space = w - origin.0 - 12.;
        let left_space = origin.0 - 12.;
        let (sign, space) = if right_space < edge.0 - origin.0 && left_space > right_space {
            (-1., left_space)
        } else {
            (1., right_space)
        };
        // Keep the handle usable when the full light range extends offscreen.
        let length = (edge.0 - origin.0).abs().min(w * 0.32).min(space);
        (length > 18.).then_some((origin, (origin.0 + sign * length, origin.1)))
    }

    /// Screen-space control for world Y, usable even when looking straight down.
    pub fn point_height_handle(&self, w: f32, h: f32) -> Option<(f32, f32)> {
        if !self.lighting_view || w < 150. || h < 50. {
            return None;
        }
        let (_, _, light) = self.selected_local_light()?;
        let (x, y) = self.camera.project(V3::from(light.position), w, h)?;
        if !(0. ..w).contains(&x) || !(0. ..h).contains(&y) {
            return None;
        }
        Some((
            (x - 58.).clamp(2., w - 114.) + 58.,
            (y - 40.).clamp(2., h - 24.),
        ))
    }

    pub fn point_move_handle(&self, w: f32, h: f32) -> Option<(f32, f32)> {
        self.point_height_handle(w, h).map(|(x, y)| (x - 58., y))
    }

    pub fn start_gizmo(&mut self, p: (f32, f32), w: f32, h: f32) -> bool {
        if let Some((x, y)) = self.point_move_handle(w, h) {
            if (x..x + 56.).contains(&p.0) && (y..y + 22.).contains(&p.1) {
                let (index, is_spot, light) = self.selected_local_light().unwrap();
                let position = V3::from(light.position);
                let forward = self.camera.forward();
                let horizontal = V3(forward.0, 0., forward.2).unit();
                let right = horizontal.cross(AXES[1]).unit();
                let depth = (position - self.camera.position).dot(forward);
                let scale = 2. * depth * (45.0_f32.to_radians() * 0.5).tan() / h;
                self.drag = Some(Drag {
                    point_light: Some(index),
                    is_spot,
                    radius_per_pixel: None,
                    height_per_pixel: None,
                    plane_move: Some((right, horizontal, scale)),
                    axis: 0,
                    start: p,
                    direction: (0., 0.),
                    original: self.scene.clone(),
                    transform: Transform::default(),
                    parent_inverse: Affine::default(),
                    world_position: position,
                });
                return true;
            }
        }
        if let Some((x, y)) = self.point_height_handle(w, h) {
            if (x..x + 56.).contains(&p.0) && (y..y + 22.).contains(&p.1) {
                let (index, is_spot, light) = self.selected_local_light().unwrap();
                let position = V3::from(light.position);
                let depth = (position - self.camera.position).dot(self.camera.forward());
                let scale = 2. * depth * (45.0_f32.to_radians() * 0.5).tan() / h;
                self.drag = Some(Drag {
                    point_light: Some(index),
                    is_spot,
                    radius_per_pixel: None,
                    height_per_pixel: Some(scale),
                    plane_move: None,
                    axis: 1,
                    start: p,
                    direction: (0., -1.),
                    original: self.scene.clone(),
                    transform: Transform::default(),
                    parent_inverse: Affine::default(),
                    world_position: position,
                });
                return true;
            }
        }
        if let Some((center, end)) = self.point_radius_handle(w, h) {
            let dx = end.0 - center.0;
            let dy = end.1 - center.1;
            let length = (dx * dx + dy * dy).sqrt();
            let distance = ((p.0 - end.0).powi(2) + (p.1 - end.1).powi(2)).sqrt();
            // Small radii overlap the move handles; use the numeric field in that case.
            if length > 18. && distance <= 9. {
                let (index, is_spot, light) = self.selected_local_light().unwrap();
                self.drag = Some(Drag {
                    point_light: Some(index),
                    is_spot,
                    radius_per_pixel: Some(light.radius / length),
                    height_per_pixel: None,
                    plane_move: None,
                    axis: 0,
                    start: p,
                    direction: (dx / length, dy / length),
                    original: self.scene.clone(),
                    transform: Transform::default(),
                    parent_inverse: Affine::default(),
                    world_position: V3::from(light.position),
                });
                return true;
            }
        }
        let Some((center, ends)) = self.gizmo(w, h) else {
            return false;
        };
        let mut best = None;
        let mut distance = 9.;
        for (a, end) in ends.iter().enumerate() {
            let (d, t) = segment_distance(p, center, *end);
            if d < distance && t > 0.2 {
                distance = d;
                best = Some(a);
            }
        }
        let Some(axis) = best else { return false };
        let end = ends[axis];
        let dx = end.0 - center.0;
        let dy = end.1 - center.1;
        let len = (dx * dx + dy * dy).sqrt();
        if len < 0.001 {
            return false;
        }
        if self.lighting_view {
            let Some((index, is_spot, light)) = self.selected_local_light() else {
                return false;
            };
            self.drag = Some(Drag {
                point_light: Some(index),
                is_spot,
                radius_per_pixel: None,
                height_per_pixel: None,
                plane_move: None,
                axis,
                start: p,
                direction: (dx / len, dy / len),
                original: self.scene.clone(),
                transform: Transform::default(),
                parent_inverse: Affine::default(),
                world_position: V3::from(light.position),
            });
            return true;
        }
        let Some(transform) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .map(|o| o.transform.clone())
        else {
            return false;
        };
        let Some(index) = self.selected else {
            return false;
        };
        let Ok(world) = self.scene.world_transforms() else {
            return false;
        };
        let parent_inverse = if let Some(parent) = self.scene.objects[index].parent {
            let Some(parent_index) = self.scene.objects.iter().position(|o| o.id == parent) else {
                return false;
            };
            let Some(inverse) = world[parent_index].inverse() else {
                return false;
            };
            inverse
        } else {
            Affine::default()
        };
        self.drag = Some(Drag {
            point_light: None,
            is_spot: false,
            radius_per_pixel: None,
            height_per_pixel: None,
            plane_move: None,
            axis,
            start: p,
            direction: (dx / len, dy / len),
            original: self.scene.clone(),
            transform,
            parent_inverse,
            world_position: V3::from(world[index].translation),
        });
        true
    }
    pub fn drag_gizmo(&mut self, p: (f32, f32)) {
        let Some(d) = &self.drag else { return };
        let delta = (p.0 - d.start.0) * d.direction.0 + (p.1 - d.start.1) * d.direction.1;
        let factor = (d.world_position - self.camera.position).length() * 0.0018;
        if let Some(index) = d.point_light {
            let light = if d.is_spot {
                self.scene
                    .spot_lights
                    .get_mut(index)
                    .map(|light| &mut light.point)
            } else {
                self.scene.point_lights.get_mut(index)
            };
            if let Some(light) = light {
                if let Some((right, forward, scale)) = d.plane_move {
                    let offset =
                        right * ((p.0 - d.start.0) * scale) + forward * ((d.start.1 - p.1) * scale);
                    let mut position = (d.world_position + offset).array();
                    position[1] = d.world_position.1;
                    if self.snap {
                        position[0] = snap_value(position[0], 1.);
                        position[2] = snap_value(position[2], 1.);
                    }
                    let candidate = gana_core::PointLight { position, ..*light };
                    if candidate.validate().is_ok() {
                        *light = candidate;
                    }
                    return;
                }
                if let Some(scale) = d.height_per_pixel {
                    let mut position = d.world_position.array();
                    let value = position[1] + delta * scale;
                    position[1] = if self.snap {
                        snap_value(value, 1.)
                    } else {
                        value
                    };
                    let candidate = gana_core::PointLight { position, ..*light };
                    if candidate.validate().is_ok() {
                        *light = candidate;
                    }
                    return;
                }
                if let Some(scale) = d.radius_per_pixel {
                    let original = if d.is_spot {
                        d.original.spot_lights[index].point.radius
                    } else {
                        d.original.point_lights[index].radius
                    };
                    let value = (original + delta * scale).clamp(0.01, 10_000.);
                    light.radius = if self.snap {
                        snap_value(value, 1.).clamp(0.01, 10_000.)
                    } else {
                        value
                    };
                    return;
                }
                let mut position = d.world_position.array();
                let value = position[d.axis] + delta * factor;
                position[d.axis] = if self.snap {
                    snap_value(value, 1.)
                } else {
                    value
                };
                let candidate = gana_core::PointLight { position, ..*light };
                if candidate.validate().is_ok() {
                    *light = candidate;
                }
            }
            return;
        }
        let Some(i) = self.selected.filter(|i| *i < self.scene.objects.len()) else {
            return;
        };
        let t = &mut self.scene.objects[i].transform;
        *t = d.transform.clone();
        match self.mode {
            Mode::Move => {
                let mut position = d.world_position.array();
                let value = position[d.axis] + delta * factor;
                position[d.axis] = if self.snap {
                    snap_value(value, 1.)
                } else {
                    value
                };
                t.position = d.parent_inverse.point(position);
            }
            Mode::Rotate => {
                let value = t.rotation[d.axis] + delta * 0.7;
                t.rotation[d.axis] = if self.snap {
                    snap_value(value, 15.)
                } else {
                    value
                };
            }
            Mode::Scale => {
                let value = (t.scale[d.axis] * (delta * 0.01).exp()).clamp(0.001, 10_000.);
                t.scale[d.axis] = if self.snap {
                    snap_value(value, 0.1).clamp(0.1, 10_000.)
                } else {
                    value
                };
            }
        }
    }
    pub fn finish_gizmo(&mut self, cancel: bool) {
        if let Some(d) = self.drag.take() {
            if cancel {
                self.scene = d.original;
            } else if let Err(error) = self
                .scene
                .world_transforms()
                .and_then(|_| self.scene.validate_box_colliders())
            {
                self.scene = d.original;
                self.status = error;
            } else if self.scene != d.original {
                self.undo.push(EditSnapshot {
                    scene: d.original,
                    hlod_groups: self.hlod_groups.clone(),
                });
                if self.undo.len() > 100 {
                    self.undo.remove(0);
                }
                self.redo.clear();
                self.dirty = true;
                self.status = if d.plane_move.is_some() {
                    "Point light moved"
                } else if d.height_per_pixel.is_some() {
                    "Point light height updated"
                } else if d.radius_per_pixel.is_some() {
                    "Point light radius updated"
                } else if d.point_light.is_some() {
                    "Point light moved"
                } else {
                    "Transform updated"
                }
                .into();
                if d.is_spot {
                    self.status = self.status.replace("Point light", "Spot light");
                }
            }
        }
    }
    pub fn pick_point_light(&mut self, p: (f32, f32), w: f32, h: f32) -> bool {
        if !self.lighting_view {
            return false;
        }
        let spot_hit = self
            .scene
            .spot_lights
            .iter()
            .enumerate()
            .filter_map(|(i, light)| {
                let center = self.camera.project(V3::from(light.point.position), w, h)?;
                let distance = ((p.0 - center.0).powi(2) + (p.1 - center.1).powi(2)).sqrt();
                (distance <= 12.).then_some((i, distance))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let hit = self
            .scene
            .point_lights
            .iter()
            .enumerate()
            .filter_map(|(i, light)| {
                let center = self.camera.project(V3::from(light.position), w, h)?;
                let distance = ((p.0 - center.0).powi(2) + (p.1 - center.1).powi(2)).sqrt();
                (distance <= 12.).then_some((i, distance))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((index, _)) =
            spot_hit.filter(|(_, distance)| hit.is_none_or(|(_, d)| *distance < d))
        {
            self.spot_light_index = Some(index);
            self.point_light_index = None;
            self.edit = None;
            self.status = "Spot light selected".into();
            return true;
        }
        if let Some((index, _)) = hit {
            self.spot_light_index = None;
            self.point_light_index = Some(index);
            self.edit = None;
            self.status = "Point light selected".into();
            true
        } else {
            false
        }
    }

    pub fn pick(&mut self, p: (f32, f32), w: f32, h: f32) {
        self.terrain_brush = None;
        self.vegetation_paint = None;
        self.terrain_paint = None;
        self.terrain_hover = None;
        self.material_view = false;
        self.audio_view = false;
        self.water_view = false;
        self.particle_page = None;
        let ray = self.camera.ray(p.0, p.1, w, h);
        self.selected = self
            .scene
            .world_transforms()
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .filter_map(|(i, world)| {
                let object = &self.scene.objects[i];
                let hit = if let Some(id) = object.mesh {
                    let inverse = world.inverse()?;
                    self.scene.asset(id)?.mesh.ray_hit(
                        inverse.point(self.camera.position.array()),
                        inverse.vector(ray.array()),
                    )
                } else {
                    crate::math::hit_cube(self.camera.position, ray, world)
                };
                hit.map(|d| (i, d))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i);
        self.edit = None;
        self.asset_view = false;
        self.reveal_selection();
        self.status = if self.selected.is_some() {
            "Object selected"
        } else {
            "No selection"
        }
        .into();
    }
    pub fn move_camera(&mut self, local: V3, dt: f32, fast: bool) {
        let (r, _, f) = self.camera.basis();
        let v = r * local.0 + V3(0., 1., 0.) * local.1 + f * local.2;
        self.camera.position = self.camera.position
            + v.unit() * (dt * if fast { 18. } else { 6. } * self.settings.camera_speed);
    }
    pub fn focus(&mut self) {
        if let Some(world) = self
            .selected
            .and_then(|i| self.scene.world_transforms().ok()?.get(i).copied())
        {
            let bounds = self
                .selected
                .and_then(|i| self.scene.objects.get(i))
                .and_then(|o| o.mesh)
                .and_then(|id| self.scene.asset(id))
                .map_or([[-0.5; 3], [0.5; 3]], |a| a.mesh.bounds());
            let center: [f32; 3] = std::array::from_fn(|i| (bounds[0][i] + bounds[1][i]) * 0.5);
            let radius = (0..8)
                .map(|corner| {
                    let p = std::array::from_fn(|i| bounds[(corner >> i) & 1][i] - center[i]);
                    V3::from(world.vector(p)).length()
                })
                .fold(0.5_f32, f32::max);
            self.camera.position =
                V3::from(world.point(center)) - self.camera.forward() * (radius * 4.0);
        }
    }
}

fn snap_value(value: f32, step: f32) -> f32 {
    (value / step).round() * step
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_material_assignment_and_removal_are_undoable() {
        let mut editor = Editor::default();
        let mesh = gana_core::Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Material::default()], vec![0])
            .unwrap();
        let id = editor
            .scene
            .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        let binding = gana_core::VirtualTextureBinding {
            mesh: id,
            material: 0,
            channel: gana_core::MaterialTextureChannel::Normal,
            manifest: "textures/normal/pages.gvt".into(),
        };
        let before = editor.scene.clone();
        assert!(editor
            .assign_virtual_texture(gana_core::VirtualTextureBinding {
                material: 99,
                ..binding.clone()
            })
            .is_err());
        assert_eq!(editor.scene, before);
        editor.assign_virtual_texture(binding.clone()).unwrap();
        let assigned = editor.scene.clone();
        editor.assign_virtual_texture(binding.clone()).unwrap();
        editor.undo();
        assert_eq!(editor.scene, before);
        editor.redo();
        assert_eq!(editor.scene, assigned);
        editor.remove_virtual_texture(id, 0, binding.channel);
        assert!(editor.scene.virtual_texture_bindings.is_empty());
        editor.undo();
        assert_eq!(editor.scene, assigned);
    }

    #[test]
    fn mesh_section_import_is_atomic_and_undoable() {
        let make = |height| {
            let mesh = gana_core::Mesh::new(
                vec![[0., 0., 0.], [1., 0., 0.], [0., height, 0.]],
                vec![[0, 1, 2]],
            )
            .unwrap();
            MeshAsset::new("Section".into(), mesh).unwrap()
        };
        let mut editor = Editor::default();
        let before = editor.scene.clone();
        let mut invalid = make(2.);
        invalid.id ^= 1;
        editor.import_mesh_sections(vec![make(1.), invalid], None);
        assert_eq!(editor.scene, before);
        editor.import_mesh_sections(vec![make(1.), make(2.)], None);
        assert_eq!(editor.scene.objects.len(), before.objects.len() + 2);
        let imported = editor.scene.clone();
        editor.undo();
        assert_eq!(editor.scene, before);
        editor.redo();
        assert_eq!(editor.scene, imported);
    }

    #[test]
    fn linked_mesh_sections_reimport_as_one_undoable_edit() {
        let make = |height| {
            MeshAsset::new(
                "Section".into(),
                gana_core::Mesh::new(
                    vec![[0., 0., 0.], [1., 0., 0.], [0., height, 0.]],
                    vec![[0, 1, 2]],
                )
                .unwrap(),
            )
            .unwrap()
        };
        let mut editor = Editor::default();
        editor.import_mesh_sections(vec![make(1.), make(2.)], Some("model.glb".into()));
        let before = editor.scene.clone();
        let source = editor.scene.asset_sources[1].id;
        editor.reimport_mesh_sections(source, vec![make(3.), make(4.)], "model.glb".into());
        assert_eq!(
            editor.status,
            "Source sections reimported; rebuild affected HLOD proxies and LOD chains"
        );
        assert_eq!(editor.scene.asset_sources[0].mesh, make(3.).id);
        assert_eq!(editor.scene.asset_sources[1].mesh, make(4.).id);
        editor.undo();
        assert_eq!(editor.scene, before);
        editor.redo();
        assert_eq!(editor.scene.asset_sources[1].mesh, make(4.).id);
    }

    #[test]
    fn duplicate_sections_import_as_baked_instances_with_notice() {
        let mut editor = Editor::default();
        let asset = MeshAsset::new(
            "Section".into(),
            gana_core::Mesh::new(
                vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
                vec![[0, 1, 2]],
            )
            .unwrap(),
        )
        .unwrap();
        let count = editor.scene.objects.len();
        editor.import_mesh_sections(vec![asset.clone(), asset], Some("model.gltf".into()));
        assert_eq!(editor.scene.objects.len(), count + 2);
        assert!(editor.scene.asset_sources.is_empty());
        assert!(editor.status.contains("identical meshes"));
    }

    #[test]
    fn scene_ui_binding_and_value_edits_support_undo() {
        let mut editor = Editor::default();
        editor
            .ui
            .add(gana_runtime::UiContent::Button("Start".into()))
            .unwrap();
        editor.begin_edit(Field::UiValue(0));
        editor.edit_char('2');
        editor.edit_char('0');
        editor.commit_edit();
        assert_eq!(editor.ui.value(0), Some(20.));
        editor.begin_edit(Field::UiText);
        editor.edit_char('G');
        editor.commit_edit();
        assert_eq!(editor.ui.text(), Some("G"));
        editor.bind_ui().unwrap();
        assert!(editor.scene.visual_ui.is_some());
        editor.undo();
        assert!(editor.scene.visual_ui.is_none());
        editor.redo();
        editor.edit_scene_ui().unwrap();
        assert_eq!(editor.ui.document.nodes.len(), 2);
        editor.unbind_ui();
        assert!(editor.scene.visual_ui.is_none());
    }

    #[test]
    fn terrain_navigation_preview_requires_a_selected_terrain() {
        let mut editor = Editor::default();
        editor.build_terrain_navigation();
        assert!(editor.navigation_preview.is_none());
        editor.add_terrain();
        editor.build_terrain_navigation();
        let preview = editor.navigation_preview.as_ref().unwrap();
        assert_eq!(preview.navigation.polygons().count(), 32 * 32);
        assert_eq!(
            preview.object,
            editor.scene.objects[editor.selected.unwrap()].id
        );
        let navigation =
            gana_runtime::NavMesh::decode(&preview.navigation.encode().unwrap()).unwrap();
        editor.clear_navigation_preview();
        assert!(editor.navigation_preview.is_none());
        editor.attach_navigation(navigation).unwrap();
        assert!(editor.navigation_preview.is_some());
    }

    #[test]
    fn world_index_export_uses_editor_cell_size() {
        let mut editor = Editor::default();
        editor.resize_world_cells(false);
        assert_eq!(editor.refresh_world_index().unwrap().cell_size(), 64.);
        for _ in 0..10 {
            editor.resize_world_cells(false);
        }
        assert_eq!(editor.world_cell_size, 16.);
        for _ in 0..20 {
            editor.resize_world_cells(true);
        }
        assert_eq!(editor.world_cell_size, 4096.);
    }

    #[test]
    fn world_index_refresh_tracks_scene_edits_and_cell_size() {
        let mut editor = Editor::default();
        editor.scene.objects = vec![gana_core::SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Object".into(),
            transform: Default::default(),
        }];
        editor.refresh_world_index().unwrap();
        editor.scene.objects[0].transform.position[0] = 200.;
        let refreshed = editor.refresh_world_index().unwrap().clone();
        assert_eq!(
            refreshed,
            gana_core::WorldPartition::from_scene(&editor.scene, editor.world_cell_size).unwrap()
        );
        editor.resize_world_cells(false);
        let resized = editor.refresh_world_index().unwrap().clone();
        assert_eq!(resized.cell_size(), editor.world_cell_size);
        assert_eq!(
            resized,
            gana_core::WorldPartition::from_scene(&editor.scene, editor.world_cell_size).unwrap()
        );
    }

    #[test]
    fn scene_graph_binding_is_undoable_and_restores_canvas() {
        let mut editor = Editor::default();
        editor.graph.positions.insert(1, [100., 120.]);
        editor.bind_graph().unwrap();
        let saved = editor.scene.visual_graph.clone();
        editor.unbind_graph();
        assert!(editor.scene.visual_graph.is_none());
        editor.undo();
        assert_eq!(editor.scene.visual_graph, saved);
        editor.graph.positions.clear();
        editor.edit_scene_graph().unwrap();
        assert_eq!(editor.graph.positions[&1], [100., 120.]);
        editor.graph.graph.nodes[0].kind = gana_runtime::NodeKind::Number(f32::NAN);
        assert!(editor.bind_graph().is_err());
        assert_eq!(editor.scene.visual_graph, saved);
    }

    #[test]
    fn dropping_to_terrain_preserves_parent_and_supports_undo() {
        let mut editor = Editor::default();
        editor.add_terrain();
        editor.add_cube();
        let parent = editor.selected.unwrap();
        editor.scene.objects[parent].transform.position = [0., 4., 0.];
        editor.add_cube();
        let child = editor.selected.unwrap();
        editor.scene.objects[child].parent = Some(editor.scene.objects[parent].id);
        editor.scene.objects[child].transform.position = [0., 2., 0.];
        let before = editor.scene.clone();
        editor.drop_to_terrain();
        let world = editor.scene.world_transforms().unwrap();
        assert!((world[child].translation[1] - 0.5).abs() < 0.0001);
        assert_eq!(
            editor.scene.objects[child].parent,
            before.objects[child].parent
        );
        editor.undo();
        assert_eq!(editor.scene, before);
        editor.redo();
        assert!(
            (editor.scene.world_transforms().unwrap()[child].translation[1] - 0.5).abs() < 0.0001
        );
    }

    #[test]
    fn scatter_variation_is_repeatable_and_keeps_objects_on_surface() {
        let mut editor = Editor::default();
        editor.add_terrain();
        editor.add_cube();
        let source = editor.selected.unwrap();
        editor.scene.objects[source].transform.position = [0., 4., 0.];
        editor.adjust_scatter_variation(true);
        editor.scatter_variation = 0.5;
        let before = editor.scene.clone();
        editor.scatter_on_terrain();
        let scattered = editor.scene.clone();
        let worlds = scattered.world_transforms().unwrap();
        for (object, world) in scattered.objects[before.objects.len()..]
            .iter()
            .zip(&worlds[before.objects.len()..])
        {
            assert_ne!(
                object.transform.scale,
                before.objects[source].transform.scale
            );
            let bottom = (0..8)
                .map(|i| {
                    world.point(std::array::from_fn(|a| {
                        if i & (1 << a) == 0 {
                            -0.5
                        } else {
                            0.5
                        }
                    }))[1]
                })
                .fold(f32::INFINITY, f32::min);
            assert!(bottom.abs() < 0.001);
        }
        editor.undo();
        assert_eq!(editor.scene, before);
        editor.scatter_on_terrain();
        assert_eq!(editor.scene, scattered);
        editor.undo();
        editor.scatter_seed += 1;
        editor.scatter_on_terrain();
        assert_ne!(editor.scene, scattered);
    }

    #[test]
    fn terrain_scatter_shares_meshes_and_undoes_as_one_edit() {
        let mut editor = Editor::default();
        editor.add_terrain();
        editor.add_cube();
        let source = editor.selected.unwrap();
        editor.scene.objects[source].transform.position = [0., 4., 0.];
        let before = editor.scene.clone();
        editor.scatter_on_terrain();
        assert_eq!(editor.scene.objects.len(), before.objects.len() + 24);
        let after = editor.scene.clone();
        for copy in &after.objects[before.objects.len()..] {
            assert_eq!(copy.mesh, before.objects[source].mesh);
            assert!((copy.transform.position[1] - 0.5).abs() < 0.0001);
        }
        editor.undo();
        assert_eq!(editor.scene, before);
        editor.scatter_on_terrain();
        assert_eq!(editor.scene, after);
    }

    #[test]
    fn scatter_settings_limit_count_and_radius() {
        let mut editor = Editor::default();
        for _ in 0..100 {
            editor.adjust_scatter(true, true);
            editor.adjust_scatter(false, true);
        }
        assert_eq!(editor.scatter_count, 128);
        assert_eq!(editor.scatter_radius, 1000.);
        for _ in 0..100 {
            editor.adjust_scatter(true, false);
            editor.adjust_scatter(false, false);
        }
        assert_eq!(editor.scatter_count, 1);
        assert_eq!(editor.scatter_radius, 1.);
        editor.add_terrain();
        editor.add_cube();
        let count = editor.scene.objects.len();
        editor.scatter_on_terrain();
        assert_eq!(editor.scene.objects.len(), count + 1);
    }

    #[test]
    fn render_scene_uses_play_snapshot_until_stopped() {
        let mut editor = Editor::default();
        editor.add_cube();
        let index = editor.selected.unwrap();
        let id = editor.scene.objects[index].id;
        editor.scene.objects[index].transform.position[1] = 2.;
        editor.scene.box_colliders.push(gana_core::BoxCollider {
            object: id,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(gana_core::BoxBody::default()),
        });
        assert!(std::ptr::eq(editor.render_scene(), &editor.scene));
        editor.start_play();
        assert!(std::ptr::eq(
            editor.render_scene(),
            editor.play.as_ref().unwrap().scene()
        ));
        for _ in 0..10 {
            editor.play.as_mut().unwrap().advance(1. / 60.).unwrap();
        }
        assert!(editor.render_scene().objects[index].transform.position[1] < 2.);
        assert_eq!(editor.scene.objects[index].transform.position[1], 2.);
        editor.stop_play();
        assert!(std::ptr::eq(editor.render_scene(), &editor.scene));
    }

    #[test]
    fn particle_sprite_toggle_is_undoable() {
        let mut editor = Editor::default();
        editor.add_cube();
        editor.toggle_particle_emitter();
        editor.toggle_particle_sprite();
        assert_eq!(
            editor.scene.particle_emitters[0].settings.sprite,
            gana_core::ParticleSprite::Soft
        );
        editor.undo();
        assert_eq!(
            editor.scene.particle_emitters[0].settings.sprite,
            gana_core::ParticleSprite::Square
        );
        editor.redo();
        assert_eq!(
            editor.scene.particle_emitters[0].settings.sprite,
            gana_core::ParticleSprite::Soft
        );
    }

    #[test]
    fn toggling_preview_switches_to_the_selected_emitter() {
        let mut editor = Editor::default();
        editor.add_cube();
        editor.toggle_particle_emitter();
        let first_index = editor.selected.unwrap();
        editor.add_cube();
        editor.toggle_particle_emitter();
        let second_index = editor.selected.unwrap();
        editor.selected = Some(first_index);
        editor.toggle_particle_preview();
        let first = editor.particle_preview.as_ref().unwrap().object;
        editor.selected = Some(second_index);
        editor.toggle_particle_preview();
        let second = editor.particle_preview.as_ref().unwrap().object;
        assert_ne!(first, second);
        assert_eq!(second, editor.scene.particle_emitters[1].object);
        editor.toggle_particle_preview();
        assert!(editor.particle_preview.is_none());
    }

    #[test]
    fn particle_preview_pause_and_step_preserve_scene_and_time() {
        let mut editor = Editor::default();
        editor.add_cube();
        editor.toggle_particle_emitter();
        let scene = editor.scene.clone();
        editor.burst_particle_preview();
        editor.toggle_particle_preview_pause();
        let paused = editor.particle_instances.clone();
        editor.advance_particle_preview(0.1);
        assert_eq!(editor.particle_instances, paused);
        editor.step_particle_preview();
        assert_ne!(editor.particle_instances, paused);
        assert!(editor.particle_preview.as_ref().unwrap().paused);
        editor.toggle_particle_preview_pause();
        assert!(!editor.particle_preview.as_ref().unwrap().paused);
        assert_eq!(editor.scene, scene);
    }

    #[test]
    fn particle_preview_switches_to_selected_emitter_and_clears_on_undo() {
        let mut editor = Editor::default();
        editor.add_cube();
        editor.toggle_particle_emitter();
        let first = editor.scene.particle_emitters[0].object;
        editor.burst_particle_preview();
        editor.add_cube();
        editor.toggle_particle_emitter();
        let second = editor.scene.particle_emitters[1].object;
        assert_ne!(first, second);
        editor.burst_particle_preview();
        assert_eq!(editor.particle_preview.as_ref().unwrap().object, second);
        assert_eq!(editor.particle_batches[0].object, second);
        editor.undo();
        assert!(editor.particle_preview.is_none());
        assert!(editor.particle_instances.is_empty());
    }

    #[test]
    fn particle_preview_burst_and_restart_do_not_edit_scene() {
        let mut editor = Editor::default();
        editor.add_cube();
        editor.toggle_particle_emitter();
        let scene = editor.scene.clone();
        editor.burst_particle_preview();
        assert_eq!(editor.particle_instances.len(), 32);
        editor.restart_particle_preview();
        assert!(editor.particle_instances.is_empty());
        editor.advance_particle_preview(0.1);
        assert!(!editor.particle_instances.is_empty());
        assert_eq!(editor.scene, scene);
    }

    #[test]
    fn selected_particle_preview_is_temporary_and_stops_on_edits() {
        let mut editor = Editor::default();
        editor.add_cube();
        editor.toggle_particle_emitter();
        editor.toggle_particle_autostart();
        let scene = editor.scene.clone();
        editor.toggle_particle_preview();
        assert!(editor.particle_preview.is_some());
        editor.advance_particle_preview(0.1);
        assert!(!editor.particle_instances.is_empty());
        assert_eq!(editor.scene, scene);
        editor.checkpoint();
        assert!(editor.particle_preview.is_none());
        assert!(editor.particle_instances.is_empty());
        editor.toggle_particle_preview();
        editor.start_play();
        assert!(editor.particle_preview.is_none());
        assert!(editor.play.is_some());
        editor.stop_play();
    }

    #[test]
    fn particle_authoring_validates_and_supports_undo() {
        let mut editor = Editor::default();
        editor.add_cube();
        editor.toggle_particle_emitter();
        let original = editor.scene.particle_emitters[0].clone();
        editor.toggle_particle_autostart();
        assert!(!editor.scene.particle_emitters[0].autostart);
        editor.begin_edit(Field::Particle(0));
        for ch in "125".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(editor.scene.particle_emitters[0].settings.rate, 125.);
        editor.begin_edit(Field::Particle(1));
        for ch in "0".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(
            editor.scene.particle_emitters[0].settings.capacity,
            original.settings.capacity
        );
        editor.undo();
        editor.undo();
        assert_eq!(editor.scene.particle_emitters[0], original);
        editor.toggle_particle_emitter();
        assert!(editor.scene.particle_emitters.is_empty());
    }

    #[test]
    fn decal_texture_is_copied_and_clear_does_not_change_scene() {
        let mut editor = Editor::default();
        let texture = gana_core::Texture::new(1, 1, vec![255, 40, 10, 255]).unwrap();
        let mesh = gana_core::Mesh::new(
            vec![[-1., 0., -1.], [1., 0., -1.], [1., 0., 1.], [-1., 0., 1.]],
            vec![[0, 2, 1], [0, 3, 2]],
        )
        .unwrap()
        .with_materials(vec![Material::default()], vec![0, 0])
        .unwrap()
        .with_textures(vec![[0., 0.]; 4], vec![texture.clone()], vec![Some(0)])
        .unwrap();
        editor.import_asset(MeshAsset::new("Textured plane".into(), mesh).unwrap());
        let before = editor.scene.clone();
        editor.use_decal_texture();
        assert_eq!(editor.decal_texture.as_ref(), Some(&texture));
        assert_eq!(editor.scene, before);
        editor.bake_top_decal();
        let decal = editor.scene.objects.last().unwrap().mesh.unwrap();
        assert_eq!(
            editor.scene.asset(decal).unwrap().mesh.textures(),
            &[texture]
        );
        editor.clear_decal_texture();
        assert!(editor.decal_texture.is_none());
        assert!(editor.scene.asset(decal).is_some());
    }

    #[test]
    fn imported_decal_texture_is_used_in_bakes_without_changing_scene() {
        let mut editor = Editor::default();
        let before = editor.scene.clone();
        let texture = gana_core::Texture::new(1, 1, vec![255, 0, 0, 128]).unwrap();
        editor.set_decal_texture(texture.clone());
        assert_eq!(editor.decal_texture, Some(texture));
        assert_eq!(editor.decal_material().base_color, [1., 1., 1., 0.999]);
        assert_eq!(editor.scene, before);
        editor.clear_decal_texture();
        assert!(editor.decal_texture.is_none());
    }

    #[test]
    fn frozen_decal_projector_moves_without_camera_or_scene_changes() {
        let mut editor = Editor::default();
        let mesh = gana_core::Mesh::new(
            vec![[-2., -2., 0.], [2., -2., 0.], [0., 2., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        editor.import_asset(MeshAsset::new("Wall".into(), mesh).unwrap());
        editor.camera.position = V3(0., 0., 5.);
        editor.camera.yaw = std::f32::consts::PI;
        editor.camera.pitch = 0.;
        editor.freeze_decal_projector();
        let frozen = editor.frozen_decal_projector.unwrap();
        editor.camera.position.0 += 2.;
        assert_eq!(
            editor.view_decal_projector().unwrap().translation,
            frozen.translation
        );
        editor.nudge_decal_projector(0, true);
        let moved = editor.view_decal_projector().unwrap();
        for i in 0..3 {
            assert!(
                (moved.translation[i] - frozen.translation[i] - frozen.basis[0][i] * 0.1).abs()
                    < 1e-5
            );
        }
        editor.release_decal_projector();
        assert!(editor.frozen_decal_projector.is_none());
    }

    #[test]
    fn frozen_decal_bakes_after_camera_moves_and_parent_can_be_selected() {
        let mut editor = Editor::default();
        let mesh = gana_core::Mesh::new(
            vec![[-2., -2., 0.], [2., -2., 0.], [0., 2., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        editor.import_asset(MeshAsset::new("Wall".into(), mesh).unwrap());
        editor.camera.position = V3(0., 0., 5.);
        editor.camera.yaw = std::f32::consts::PI;
        editor.camera.pitch = 0.;
        let source = editor.selected.unwrap();
        editor.bake_frozen_decal();
        assert_eq!(editor.selected, Some(source));
        editor.freeze_decal_projector();
        editor.camera.position.0 = 100.;
        editor.bake_frozen_decal();
        assert_ne!(editor.selected, Some(source));
        assert_eq!(
            editor.scene.objects[editor.selected.unwrap()].parent,
            Some(editor.scene.objects[source].id)
        );
        editor.select_object_parent();
        assert_eq!(editor.selected, Some(source));
    }

    #[test]
    fn frozen_decal_rotation_is_reversible_and_preserves_position() {
        let mut editor = Editor::default();
        let original = Affine::default();
        editor.frozen_decal_projector = Some(original);
        for axis in 0..3 {
            editor.rotate_decal_projector(axis, true);
            editor.rotate_decal_projector(axis, false);
        }
        let rotated = editor.frozen_decal_projector.unwrap();
        assert_eq!(rotated.translation, original.translation);
        for (a, b) in rotated
            .basis
            .iter()
            .flatten()
            .zip(original.basis.iter().flatten())
        {
            assert!((a - b).abs() < 1e-5);
        }
    }

    #[test]
    fn decal_projector_tracks_camera_and_toggle_without_scene_edits() {
        let mut editor = Editor::default();
        let mesh = gana_core::Mesh::new(
            vec![[-2., -2., 0.], [2., -2., 0.], [0., 2., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        editor.import_asset(MeshAsset::new("Wall".into(), mesh).unwrap());
        editor.camera.position = V3(0., 0., 5.);
        editor.camera.yaw = std::f32::consts::PI;
        editor.camera.pitch = 0.;
        let before = editor.scene.clone();
        editor.toggle_decal_projector();
        assert!(editor.decal_projector_visible);
        let projector = editor.view_decal_projector().unwrap();
        assert!(projector.translation[2].abs() < 1e-5);
        editor.toggle_decal_projector();
        assert!(!editor.decal_projector_visible);
        assert_eq!(editor.scene, before);
    }

    #[test]
    fn decal_surface_validates_and_resets() {
        let mut editor = Editor::default();
        editor.begin_edit(Field::DecalSurface(0));
        editor.edit.as_mut().unwrap().text = "0.01".into();
        editor.commit_edit();
        assert_eq!(editor.decal_surface[0], 0.01);
        editor.begin_edit(Field::DecalSurface(1));
        editor.edit.as_mut().unwrap().text = "NaN".into();
        editor.commit_edit();
        assert_eq!(editor.decal_surface[1], 0.25);
        editor.reset_decal_surface();
        assert_eq!(editor.decal_surface, [0.002, 0.25]);
    }

    #[test]
    fn decal_tint_validates_and_applies_to_bakes() {
        let mut editor = Editor::default();
        editor.begin_edit(Field::DecalTint(3));
        for ch in "0.4".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(editor.decal_material().base_color[3], 0.4);
        editor.begin_edit(Field::DecalTint(0));
        for ch in "2".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(editor.decal_tint[0], 0.12);
        editor.reset_decal_tint();
        assert_eq!(editor.decal_tint, [0.12, 0.12, 0.12, 1.]);
    }

    #[test]
    fn view_decal_size_edits_validate_and_reset() {
        let mut editor = Editor::default();
        editor.begin_edit(Field::ViewDecalSize(0));
        for ch in "2.5".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(editor.view_decal_size, [2.5, 1., 0.5]);
        editor.begin_edit(Field::ViewDecalSize(1));
        for ch in "-2".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(editor.view_decal_size[1], 1.);
        editor.reset_view_decal_size();
        assert_eq!(editor.view_decal_size, [1., 1., 0.5]);
    }

    #[test]
    fn view_decal_hits_selected_scaled_mesh_and_undoes() {
        let mut editor = Editor::default();
        let mesh = gana_core::Mesh::new(
            vec![[-2., -2., 0.], [2., -2., 0.], [0., 2., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        editor.import_asset(MeshAsset::new("Wall".into(), mesh).unwrap());
        let index = editor.selected.unwrap();
        editor.scene.objects[index].transform = Transform {
            position: [4., 2., 3.],
            scale: [2., 3., 0.5],
            ..Default::default()
        };
        editor.camera.position = V3(4., 2., 8.);
        editor.camera.yaw = std::f32::consts::PI;
        editor.camera.pitch = 0.;
        let before = editor.scene.clone();
        editor.bake_view_decal();
        assert_eq!(editor.scene.objects.len(), before.objects.len() + 1);
        assert_eq!(
            editor.scene.objects.last().unwrap().parent,
            Some(before.objects[index].id)
        );
        editor.undo();
        assert_eq!(editor.scene, before);
        editor.selected = Some(index);
        editor.camera.yaw = 0.;
        editor.bake_view_decal();
        assert_eq!(editor.scene, before);
    }

    #[test]
    fn top_decal_bake_is_parented_and_undoable() {
        let mut editor = Editor::default();
        let mesh = gana_core::Mesh::new(
            vec![[-1., 0., -1.], [1., 0., -1.], [1., 0., 1.], [-1., 0., 1.]],
            vec![[0, 2, 1], [0, 3, 2]],
        )
        .unwrap();
        editor.import_asset(MeshAsset::new("Plane".into(), mesh).unwrap());
        let before = editor.scene.clone();
        let parent = editor.scene.objects[editor.selected.unwrap()].id;
        editor.bake_top_decal();
        assert_eq!(editor.scene.objects.len(), before.objects.len() + 1);
        assert_eq!(editor.scene.objects.last().unwrap().parent, Some(parent));
        assert_eq!(
            gana_core::scene_io::decode(&gana_core::scene_io::encode(&editor.scene).unwrap())
                .unwrap(),
            editor.scene
        );
        editor.undo();
        assert_eq!(editor.scene, before);
        editor.selected = editor.scene.objects.iter().position(|o| o.id == parent);
        editor.bake_top_decal();
        editor.undo();
        editor.selected = None;
        editor.bake_top_decal();
        assert_eq!(editor.scene, before);
    }

    #[test]
    fn particle_radius_edit_is_validated_and_undoable() {
        let mut editor = Editor::default();
        editor.add_cube();
        editor.toggle_particle_emitter();
        editor.begin_edit(Field::Particle(26));
        for ch in "2.5".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(
            editor.scene.particle_emitters[0].settings.emission_radius,
            2.5
        );
        editor.begin_edit(Field::Particle(26));
        for ch in "-1".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(
            editor.scene.particle_emitters[0].settings.emission_radius,
            2.5
        );
        editor.undo();
        assert_eq!(
            editor.scene.particle_emitters[0].settings.emission_radius,
            0.
        );
    }

    #[test]
    fn particle_inherited_velocity_edit_is_validated_and_undoable() {
        let mut editor = Editor::default();
        editor.add_cube();
        editor.toggle_particle_emitter();
        editor.begin_edit(Field::Particle(25));
        for ch in "0.5".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(
            editor.scene.particle_emitters[0].settings.inherit_velocity,
            0.5
        );
        editor.begin_edit(Field::Particle(25));
        for ch in "3".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(
            editor.scene.particle_emitters[0].settings.inherit_velocity,
            0.5
        );
        editor.undo();
        assert_eq!(
            editor.scene.particle_emitters[0].settings.inherit_velocity,
            1.
        );
    }

    #[test]
    fn particle_inspector_edits_color_and_motion_with_undo() {
        let mut editor = Editor::default();
        editor.add_cube();
        editor.toggle_particle_emitter();
        editor.show_particle_inspector();
        assert_eq!(editor.particle_page, Some(0));
        let original = editor.scene.particle_emitters[0].clone();
        editor.begin_edit(Field::Particle(12));
        for ch in "2".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(editor.scene.particle_emitters[0].settings.gravity[0], 2.);
        editor.begin_edit(Field::Particle(17));
        for ch in "0.25".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(
            editor.scene.particle_emitters[0].settings.color_start[0],
            0.25
        );
        editor.undo();
        editor.undo();
        assert_eq!(editor.scene.particle_emitters[0], original);
    }

    #[test]
    fn play_extracts_scene_particles_and_clears_on_stop() {
        let mut editor = Editor::default();
        editor.add_cube();
        let object = editor.scene.objects[editor.selected.unwrap()].id;
        editor
            .scene
            .particle_emitters
            .push(gana_core::SceneParticleEmitter {
                object,
                seed: 1,
                autostart: true,
                settings: gana_core::ParticleSettings {
                    rate: 120.,
                    ..Default::default()
                },
            });
        editor.start_play();
        assert!(editor.play.is_some());
        editor.advance_particles(0.1);
        assert!(!editor.particle_instances.is_empty());
        editor.stop_play();
        assert!(editor.scene_particles.is_none() && editor.particle_instances.is_empty());
    }

    #[test]
    fn custom_particle_sprite_is_validated_and_undoable() {
        let mut editor = Editor::default();
        editor.toggle_particle_emitter();
        let index = editor.selected_particle_index().unwrap();
        let texture = gana_core::Texture::new(1, 1, vec![10, 20, 30, 128]).unwrap();
        editor.set_particle_sprite_texture(texture.clone());
        assert_eq!(
            editor.scene.particle_emitters[index]
                .settings
                .sprite_texture,
            Some(texture)
        );
        editor.clear_particle_sprite_texture();
        assert!(editor.scene.particle_emitters[index]
            .settings
            .sprite_texture
            .is_none());
        editor.undo();
        assert!(editor.scene.particle_emitters[index]
            .settings
            .sprite_texture
            .is_some());
        let oversized = gana_core::Texture::new(257, 1, vec![0; 257 * 4]).unwrap();
        editor.set_particle_sprite_texture(oversized);
        assert!(editor.scene.particle_emitters[index]
            .settings
            .sprite_texture
            .is_some());
    }

    #[test]
    fn particle_components_follow_duplicate_delete_and_undo() {
        let mut editor = Editor::default();
        editor.add_cube();
        let object = editor.scene.objects[editor.selected.unwrap()].id;
        editor
            .scene
            .particle_emitters
            .push(gana_core::SceneParticleEmitter {
                object,
                seed: 7,
                autostart: true,
                settings: Default::default(),
            });
        let original = editor.scene.clone();
        editor.duplicate();
        assert_eq!(editor.scene.particle_emitters.len(), 2);
        editor.scene.validate_particles().unwrap();
        editor.delete();
        assert_eq!(editor.scene, original);
        editor.undo();
        assert_eq!(editor.scene.particle_emitters.len(), 2);
        editor.redo();
        assert_eq!(editor.scene, original);
    }

    #[test]
    fn audio_edits_duplicate_delete_and_undo() {
        let mut editor = Editor::default();
        editor.add_cube();
        let clip = gana_core::AudioClip::new(8_000, 1, vec![0.5]).unwrap();
        editor.attach_audio(clip).unwrap();
        editor.edit_audio(0);
        editor.edit_audio(1);
        let original = editor.scene.clone();
        editor.duplicate();
        assert_eq!(editor.scene.audio_emitters.len(), 2);
        assert_eq!(editor.scene.audio_clips.len(), 1);
        editor.delete();
        assert_eq!(editor.scene, original);
        editor.undo();
        assert_eq!(editor.scene.audio_emitters.len(), 2);
        editor.redo();
        editor.selected = editor
            .scene
            .objects
            .iter()
            .position(|o| o.id == original.audio_emitters[0].object);
        editor.edit_audio(3);
        assert!(editor.scene.audio_clips.is_empty());
        assert!(editor.scene.audio_emitters.is_empty());
        editor.undo();
        assert_eq!(editor.scene, original);
    }

    #[test]
    fn audio_values_validate_and_support_undo() {
        let mut editor = Editor::default();
        editor.add_cube();
        editor
            .attach_audio(gana_core::AudioClip::new(8_000, 1, vec![0.5]).unwrap())
            .unwrap();
        let original = editor.scene.clone();
        editor.begin_edit(Field::Audio(0));
        for ch in "0.25".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(editor.scene.audio_emitters[0].gain, 0.25);
        let changed = editor.scene.clone();
        editor.begin_edit(Field::Audio(3));
        for ch in "0.5".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(editor.scene, changed);
        editor.cycle_audio_bus();
        assert_eq!(
            editor.scene.audio_emitters[0].bus,
            gana_core::SceneAudioBus::Music
        );
        editor.undo();
        assert_eq!(editor.scene, changed);
        editor.undo();
        assert_eq!(editor.scene, original);
    }

    #[test]
    fn box_buoyancy_edits_are_undoable() {
        let mut editor = Editor::default();
        editor.add_cube();
        editor.edit_box_collider(0);
        editor.edit_box_body(0);
        editor.edit_box_body(4);
        assert_eq!(
            editor.scene.box_colliders[0]
                .body
                .unwrap()
                .buoyancy
                .unwrap()
                .density_ratio,
            1.
        );
        editor.edit_box_body(5);
        assert_eq!(
            editor.scene.box_colliders[0]
                .body
                .unwrap()
                .buoyancy
                .unwrap()
                .density_ratio,
            1.25
        );
        editor.edit_box_body(7);
        assert_eq!(
            editor.scene.box_colliders[0]
                .body
                .unwrap()
                .buoyancy
                .unwrap()
                .drag,
            0.
        );
        editor.undo();
        assert_eq!(
            editor.scene.box_colliders[0]
                .body
                .unwrap()
                .buoyancy
                .unwrap()
                .drag,
            2.
        );
        editor.redo();
        assert_eq!(
            editor.scene.box_colliders[0]
                .body
                .unwrap()
                .buoyancy
                .unwrap()
                .drag,
            0.
        );
    }

    #[test]
    fn box_colliders_follow_editor_edits_and_duplicates() {
        let mut editor = Editor::default();
        let id = editor.scene.objects[0].id;
        editor.edit_box_collider(0);
        assert_eq!(editor.scene.box_colliders[0].object, id);
        editor.edit_box_collider(1);
        assert!(editor.scene.box_colliders[0].trigger);
        editor.edit_box_collider(3);
        assert!(editor.scene.box_colliders[0].half_extents[0] > 0.5);
        let before = editor.scene.clone();
        editor.duplicate();
        assert_eq!(editor.scene.box_colliders.len(), 2);
        editor.delete();
        assert_eq!(editor.scene, before);
        editor.undo();
        assert_eq!(editor.scene.box_colliders.len(), 2);
    }

    #[test]
    fn dynamic_box_commands_are_undoable_and_reject_triggers() {
        let mut editor = Editor::default();
        editor.edit_box_collider(0);
        editor.edit_box_body(0);
        assert!(editor.scene.box_colliders[0].body.is_some());
        editor.edit_box_body(1);
        assert_eq!(editor.scene.box_colliders[0].body.unwrap().mass, 2.);
        editor.edit_box_collider(1);
        assert!(!editor.scene.box_colliders[0].trigger);
        editor.undo();
        assert_eq!(editor.scene.box_colliders[0].body.unwrap().mass, 1.);
        editor.edit_box_body(0);
        editor.edit_box_collider(1);
        assert!(editor.scene.box_colliders[0].trigger);
        editor.edit_box_body(0);
        assert!(editor.scene.box_colliders[0].body.is_none());
    }

    #[test]
    fn contact_shading_is_session_only() {
        let mut editor = Editor::default();
        let scene = editor.scene.clone();
        editor.toggle_contact_shading();
        assert!(editor.contact_shading);
        assert_eq!(editor.scene, scene);
        editor.toggle_contact_shading();
        assert!(!editor.contact_shading);
    }

    #[test]
    fn contact_settings_validate_and_remain_outside_scene_data() {
        let mut e = Editor::default();
        let scene = e.scene.clone();
        e.begin_edit(Field::Contact(0));
        e.edit.as_mut().unwrap().text = "1.2".into();
        e.commit_edit();
        assert_eq!(e.contact_settings[0], 1.2);
        assert!(e.set_contact_setting(1, f32::NAN).is_err());
        assert!(e.set_contact_setting(0, 0.0).is_err());
        assert!(e.set_contact_setting(2, 1.0).is_err());
        e.set_contact_setting(1, 0.0).unwrap();
        assert_eq!(e.scene, scene);
    }

    #[test]
    fn viewport_diagnostics_are_session_only() {
        let mut editor = Editor::default();
        let scene = editor.scene.clone();
        editor.toggle_viewport_diagnostics();
        assert!(editor.viewport_diagnostics);
        assert_eq!(editor.scene, scene);
        editor.toggle_viewport_diagnostics();
        assert!(!editor.viewport_diagnostics);
    }

    #[test]
    fn adaptive_resolution_is_session_only() {
        let mut editor = Editor::default();
        let scene = editor.scene.clone();
        editor.toggle_adaptive_resolution();
        assert!(editor.adaptive_resolution);
        assert_eq!(editor.scene, scene);
        editor.toggle_adaptive_resolution();
        assert!(!editor.adaptive_resolution);
        for fps in [120, 30, 60] {
            editor.cycle_adaptive_target();
            assert_eq!(editor.adaptive_target.fps(), fps);
        }
        assert_eq!(editor.scene, scene);
    }

    #[test]
    fn physics_debug_does_not_modify_scene_or_undo() {
        let mut editor = Editor::default();
        editor.edit_box_collider(0);
        let scene = editor.scene.clone();
        let undo_count = editor.undo.len();
        editor.toggle_physics_debug();
        assert!(editor.physics_debug);
        editor.toggle_physics_debug();
        assert!(!editor.physics_debug);
        assert_eq!(editor.scene, scene);
        assert_eq!(editor.undo.len(), undo_count);
    }

    #[test]
    fn distance_limits_are_authored_validated_and_pruned_with_undo() {
        use gana_core::{BoxBody, BoxCollider, SceneObject, Transform};
        let mut e = Editor {
            scene: Scene::default(),
            ..Default::default()
        };
        for (id, x) in [(1, 0.), (2, 3.), (3, 6.)] {
            e.scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: id.to_string(),
                transform: Transform {
                    position: [x, 0., 0.],
                    ..Default::default()
                },
            });
            e.scene.box_colliders.push(BoxCollider {
                object: id,
                half_extents: [0.5; 3],
                trigger: false,
                body: (id == 1).then(BoxBody::default),
            });
        }
        e.selected = Some(0);
        e.begin_distance_limit();
        assert_eq!(e.distance_source, Some(1));
        e.finish_distance_limit(2);
        assert_eq!(e.scene.box_distance_limits[0].max_distance, 3.);
        let encoded = gana_core::scene_io::encode(&e.scene).unwrap();
        let decoded = gana_core::scene_io::decode(&encoded).unwrap();
        let play = gana_runtime::PlaySession::new_with_colliders(
            &decoded,
            [10., 3., 0.],
            &decoded.box_colliders,
        )
        .unwrap();
        assert_eq!(play.distance_limit_diagnostics().len(), 1);
        e.begin_distance_limit();
        e.finish_distance_limit(2);
        assert_eq!(e.scene.box_distance_limits.len(), 1);
        e.begin_edit(Field::DistanceLimit(0, false));
        e.edit = Some(Edit {
            field: Field::DistanceLimit(0, false),
            text: "1.5".into(),
            replace: false,
        });
        e.commit_edit();
        assert_eq!(e.scene.box_distance_limits[0].min_distance, 1.5);
        e.begin_edit(Field::DistanceLimit(0, true));
        e.edit = Some(Edit {
            field: Field::DistanceLimit(0, true),
            text: "1".into(),
            replace: false,
        });
        e.commit_edit();
        assert_eq!(e.scene.box_distance_limits[0].max_distance, 3.);
        e.edit_box_body(0);
        assert!(e.scene.box_colliders[0].body.is_some());
        e.edit_box_collider(1);
        assert!(!e.scene.box_colliders[0].trigger);
        e.remove_distance_limit(0);
        assert!(e.scene.box_distance_limits.is_empty());
        e.undo();
        assert_eq!(e.scene.box_distance_limits.len(), 1);
        e.edit_box_collider(2);
        assert!(e.scene.box_distance_limits.is_empty());
        e.undo();
        assert_eq!(e.scene.box_distance_limits.len(), 1);
        e.selected = Some(1);
        e.delete();
        assert!(e.scene.box_distance_limits.is_empty());
        e.undo();
        assert!(e.scene.validate_box_distance_limits().is_ok());
        assert_eq!(e.scene.box_distance_limits.len(), 1);
    }

    #[test]
    fn dynamic_boxes_reject_rotation_and_parenting_without_losing_edits() {
        let mut editor = Editor::default();
        let body = editor.scene.objects[0].id;
        editor.edit_box_collider(0);
        editor.edit_box_body(0);
        editor.begin_edit(Field::Value(1, 0));
        for ch in "30".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(editor.scene.objects[0].transform.rotation[0], 0.);
        editor.add_cube();
        let child = editor.scene.objects[editor.selected.unwrap()].id;
        let before = editor.scene.clone();
        editor.parenting = Some(child);
        editor.apply_parent(Some(body));
        assert_eq!(editor.scene, before);
        assert!(editor.scene.validate_box_colliders().is_ok());
    }

    #[test]
    fn play_restores_camera_and_keeps_editor_scene_unchanged() {
        let mut editor = Editor::default();
        editor.add_terrain();
        let before = editor.scene.clone();
        let camera = editor.camera;
        editor.start_play();
        let play = editor.play.as_mut().unwrap();
        play.input().set_key(87, true);
        play.advance(1. / 60.).unwrap();
        editor.update_play_camera();
        let first_person = editor.camera.position;
        editor.toggle_play_camera();
        assert_ne!(editor.camera.position, first_person);
        editor.toggle_play_camera();
        editor.toggle_play_pause();
        assert!(editor.play.as_ref().unwrap().paused());
        editor.step_play();
        editor.stop_play();
        assert!(editor.play.is_none());
        assert_eq!(editor.camera.position, camera.position);
        assert_eq!(editor.scene, before);
    }

    #[test]
    fn mesh_ray_collider_can_be_toggled_and_undone() {
        let mut editor = Editor::default();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/pyramid.gltf");
        editor.import_asset(gana_assets::import_gltf(&path).unwrap());
        let id = editor.scene.objects[editor.selected.unwrap()].id;
        editor.toggle_mesh_ray_collider();
        assert_eq!(editor.scene.mesh_ray_colliders, vec![id]);
        editor.toggle_mesh_ray_collider();
        assert!(editor.scene.mesh_ray_colliders.is_empty());
        editor.undo();
        assert_eq!(editor.scene.mesh_ray_colliders, vec![id]);
        editor.delete();
        assert!(editor.scene.mesh_ray_colliders.is_empty());
    }

    #[test]
    fn selected_camera_key_transform_edits_preserve_roll() {
        let mut editor = Editor::default();
        editor.camera.roll = 0.4;
        editor.capture_camera_key();
        editor.capture_camera_key();
        editor.begin_edit(Field::CameraSequence(4));
        editor.edit.as_mut().unwrap().text = "1".into();
        editor.commit_edit();
        for (field, value) in [(8, "12"), (9, "3"), (10, "-4"), (11, "90"), (12, "30")] {
            editor.begin_edit(Field::CameraSequence(field));
            editor.edit.as_mut().unwrap().text = value.into();
            editor.commit_edit();
        }
        let key = editor.camera_keys[0];
        assert_eq!(key.position, [12., 3., -4.]);
        editor.preview_camera_sequence_at(0.);
        assert!((editor.camera.yaw.to_degrees() - 90.).abs() < 0.001);
        assert!((editor.camera.pitch.to_degrees() - 30.).abs() < 0.001);
        assert!((editor.camera.roll - 0.4).abs() < 0.001);
        editor.begin_edit(Field::CameraSequence(12));
        editor.edit.as_mut().unwrap().text = "100".into();
        editor.commit_edit();
        assert_eq!(editor.camera_keys[0].rotation, key.rotation);
    }

    #[test]
    fn selected_camera_keys_edit_and_remove_without_reordering() {
        let mut editor = Editor::default();
        for x in 0..3 {
            editor.camera.position = V3(x as f32, 0., 0.);
            editor.capture_camera_key();
        }
        editor.begin_edit(Field::CameraSequence(4));
        editor.edit.as_mut().unwrap().text = "2".into();
        editor.commit_edit();
        assert_eq!(editor.camera_key_index, Some(1));
        assert_eq!(editor.camera.position, V3(1., 0., 0.));
        editor.begin_edit(Field::CameraSequence(6));
        editor.edit.as_mut().unwrap().text = "80".into();
        editor.commit_edit();
        assert_eq!(editor.camera_keys[1].vertical_fov, 80.);
        assert_eq!(editor.camera_keys[2].vertical_fov, 45.);
        editor.begin_edit(Field::CameraSequence(5));
        editor.edit.as_mut().unwrap().text = "3".into();
        editor.commit_edit();
        assert_eq!(editor.camera_keys[1].time, 1.);
        editor.remove_selected_camera_key();
        assert_eq!(editor.camera_keys.len(), 2);
        assert_eq!(editor.camera_keys[1].time, 2.);
        editor.begin_edit(Field::CameraSequence(4));
        editor.edit.as_mut().unwrap().text = "0".into();
        editor.commit_edit();
        assert_eq!(editor.camera_key_index, Some(1));
    }

    #[test]
    fn camera_key_roll_edit_preserves_forward_and_validates() {
        let mut editor = Editor::default();
        editor.capture_camera_key();
        let original = editor.camera_keys[0].rotation.rotate_vector([0., 0., 1.]);
        editor.begin_edit(Field::CameraSequence(3));
        editor.edit.as_mut().unwrap().text = "90".into();
        editor.commit_edit();
        let key = editor.camera_keys[0];
        let forward = key.rotation.rotate_vector([0., 0., 1.]);
        assert!((V3::from(original) - V3::from(forward)).length() < 1e-5);
        editor.preview_camera_sequence_at(0.);
        assert!((editor.camera.roll - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        editor.begin_edit(Field::CameraSequence(3));
        editor.edit.as_mut().unwrap().text = "NaN".into();
        editor.commit_edit();
        assert_eq!(editor.camera_keys[0].rotation, key.rotation);
    }

    #[test]
    fn cinematic_preview_applies_and_restores_camera_roll() {
        let mut editor = Editor::default();
        editor.camera.roll = 0.;
        editor.capture_camera_key();
        editor.camera.roll = 1.;
        editor.capture_camera_key();
        editor.preview_camera_sequence_at(0.5);
        assert!(
            (editor.camera.roll - 0.5).abs() < 1e-5,
            "{:?} {}",
            editor.camera_keys,
            editor.status
        );
        editor.start_cinematic_play();
        editor.play.as_mut().unwrap().seek_cinematic(1.).unwrap();
        editor.update_play_camera();
        assert!((editor.camera.roll - 1.).abs() < 1e-5);
        editor.stop_cinematic_camera();
        assert!((editor.camera.roll - 0.5).abs() < 1e-5);
        editor.stop_play();
    }

    #[test]
    fn cinematic_preview_applies_and_restores_camera_fov() {
        let mut editor = Editor::default();
        editor.camera.vertical_fov = 50.;
        editor.capture_camera_key();
        editor.camera.vertical_fov = 90.;
        editor.capture_camera_key();
        editor.preview_camera_sequence_at(0.5);
        assert_eq!(
            editor.camera.vertical_fov, 70.,
            "{:?} {}",
            editor.camera_keys, editor.status
        );
        editor.start_cinematic_play();
        let play = editor.play.as_mut().unwrap();
        play.seek_cinematic(1.).unwrap();
        editor.update_play_camera();
        assert_eq!(editor.camera.vertical_fov, 90.);
        editor.stop_cinematic_camera();
        assert_eq!(editor.camera.vertical_fov, 70.);
        editor.stop_play();
    }

    #[test]
    fn cinematic_play_uses_track_and_returns_to_player_camera() {
        let mut editor = Editor::default();
        editor.camera.position = V3(0., 2., 0.);
        editor.camera.yaw = 1.;
        editor.camera.pitch = 0.3;
        editor.capture_camera_key();
        editor.camera.position = V3(10., 2., 0.);
        editor.capture_camera_key();
        editor.preview_camera_sequence_at(0.5);
        editor.add_cinematic_marker();
        editor.start_cinematic_play();
        assert!(editor.play.is_some());
        assert_eq!(editor.camera.position, V3(0., 2., 0.));
        let play = editor.play.as_mut().unwrap();
        for _ in 0..30 {
            play.advance(1. / 60.).unwrap();
        }
        let markers = play.drain_cinematic_events();
        assert_eq!(markers.len(), 1);
        editor.update_play_camera();
        assert_eq!(editor.camera.position, V3(5., 2., 0.));
        editor.stop_cinematic_camera();
        assert!(editor
            .play
            .as_ref()
            .unwrap()
            .cinematic_pose()
            .unwrap()
            .is_none());
        editor.stop_play();
        assert!(editor.play.is_none());
    }

    #[test]
    fn localization_editor_updates_entries_rules_and_fallback() {
        let mut editor = Editor::default();
        editor.begin_edit(Field::Localization(0));
        editor.edit.as_mut().unwrap().text = "fr".into();
        editor.commit_edit();
        editor.begin_edit(Field::Localization(1));
        editor.edit.as_mut().unwrap().text = "menu.start".into();
        editor.commit_edit();
        editor.begin_edit(Field::Localization(2));
        editor.edit.as_mut().unwrap().text = "Jouer".into();
        editor.commit_edit();
        editor
            .localization_command(Command::SetLocalizationEntry)
            .unwrap();
        editor
            .localization_command(Command::CycleLocalizationRule)
            .unwrap();
        editor.localization_text.clear();
        editor
            .localization_command(Command::LoadLocalizationEntry)
            .unwrap();
        assert_eq!(editor.localization_text, "Jouer");
        assert_eq!(
            editor
                .localization
                .translate("fr-CA", "menu.start", None)
                .unwrap(),
            "Jouer"
        );
        editor.begin_edit(Field::Localization(3));
        editor.edit.as_mut().unwrap().text = "fr".into();
        editor.commit_edit();
        assert_eq!(editor.localization.fallback_locale(), "fr");
        editor
            .localization_command(Command::RemoveLocalizationEntry)
            .unwrap();
        assert!(editor
            .localization
            .translate("fr", "menu.start", None)
            .is_err());
    }

    #[test]
    fn localization_binding_and_ui_keys_support_undo() {
        let mut editor = Editor::default();
        let id = editor
            .ui
            .add(gana_runtime::UiContent::Button("Start".into()))
            .unwrap();
        editor.ui.selected = id;
        editor.begin_edit(Field::UiLocalizationKey);
        editor.edit.as_mut().unwrap().text = "menu.start".into();
        editor.commit_edit();
        assert_eq!(
            editor
                .ui
                .selected_node()
                .unwrap()
                .localization_key
                .as_deref(),
            Some("menu.start")
        );
        assert!(editor.ui.undo());
        assert!(editor
            .ui
            .selected_node()
            .unwrap()
            .localization_key
            .is_none());
        assert!(editor.ui.redo());
        editor.bind_localization().unwrap();
        let saved = editor.scene.localization_catalog.clone().unwrap();
        editor.remove_scene_localization();
        assert!(editor.edit_scene_localization().is_err());
        editor.undo();
        editor.edit_scene_localization().unwrap();
        assert_eq!(editor.localization.encode().unwrap(), saved);
    }

    #[test]
    fn scene_cinematic_binding_supports_undo_and_playback() {
        let mut editor = Editor::default();
        assert!(editor.bind_scene_cinematic().is_err());
        editor.capture_camera_key();
        editor.capture_camera_key();
        editor.preview_camera_sequence_at(0.5);
        editor.add_cinematic_marker();
        editor.bind_scene_cinematic().unwrap();
        let bound = editor.scene.cinematic_timeline.clone().unwrap();
        editor.clear_camera_sequence();
        editor.edit_scene_cinematic().unwrap();
        assert_eq!(
            editor.cinematic_timeline().unwrap().encode().unwrap(),
            bound
        );
        editor.start_scene_cinematic_play();
        assert!(editor
            .play
            .as_ref()
            .unwrap()
            .cinematic_pose()
            .unwrap()
            .is_some());
        editor.stop_cinematic_camera();
        editor.stop_play();
        editor.remove_scene_cinematic();
        assert!(editor.scene.cinematic_timeline.is_none());
        editor.undo();
        assert_eq!(editor.scene.cinematic_timeline.as_ref(), Some(&bound));
        editor.redo();
        assert!(editor.scene.cinematic_timeline.is_none());
        assert!(editor.edit_scene_cinematic().is_err());
    }

    #[test]
    fn cinematic_editor_round_trip_preserves_markers_on_invalid_load() {
        let mut editor = Editor::default();
        editor.capture_camera_key();
        editor.capture_camera_key();
        editor.preview_camera_sequence_at(0.5);
        editor.add_cinematic_marker();
        let text = editor.cinematic_timeline().unwrap().encode().unwrap();
        let mut restored = Editor::default();
        restored.load_cinematic_timeline(&text).unwrap();
        assert_eq!(restored.cinematic_markers[0].time, 0.5);
        assert!(restored.load_cinematic_timeline("invalid").is_err());
        assert_eq!(
            restored.cinematic_timeline().unwrap().encode().unwrap(),
            text
        );
    }

    #[test]
    fn cinematic_duration_supports_camera_holds_and_late_markers() {
        let mut editor = Editor::default();
        editor.camera.position = V3(0., 0., 0.);
        editor.capture_camera_key();
        editor.camera.position = V3(10., 0., 0.);
        editor.capture_camera_key();
        editor.begin_edit(Field::CinematicDuration);
        editor.edit.as_mut().unwrap().text = "3".into();
        editor.commit_edit();
        editor.preview_cinematic_at(2.5);
        assert_eq!(editor.camera.position, V3(10., 0., 0.));
        editor.add_cinematic_marker();
        assert_eq!(editor.cinematic_markers[0].time, 2.5);
        editor.begin_edit(Field::CinematicDuration);
        editor.edit.as_mut().unwrap().text = "2".into();
        editor.commit_edit();
        assert_eq!(editor.cinematic_duration, 3.);
        editor.begin_edit(Field::SelectedCinematicMarkerTime);
        editor.edit.as_mut().unwrap().text = "2.75".into();
        editor.commit_edit();
        assert_eq!(editor.cinematic_markers[0].time, 2.75);
        let text = editor.cinematic_timeline().unwrap().encode().unwrap();
        let mut restored = Editor::default();
        restored.load_cinematic_timeline(&text).unwrap();
        assert_eq!(restored.cinematic_duration, 3.);
        restored.preview_cinematic_at(3.);
        assert_eq!(restored.camera.position, V3(10., 0., 0.));
        restored.preview_cinematic_at(4.);
        assert_eq!(restored.camera_preview_time, 3.);
    }

    #[test]
    fn selected_cinematic_markers_edit_and_remove_independently() {
        let mut editor = Editor::default();
        editor.capture_camera_key();
        editor.capture_camera_key();
        editor.preview_camera_sequence_at(0.25);
        editor.add_cinematic_marker();
        editor.preview_camera_sequence_at(0.75);
        editor.add_cinematic_marker();
        editor.begin_edit(Field::CinematicMarkerSelection);
        editor.edit.as_mut().unwrap().text = "1".into();
        editor.commit_edit();
        editor.begin_edit(Field::SelectedCinematicMarkerName);
        editor.edit.as_mut().unwrap().text = "Opening".into();
        editor.commit_edit();
        editor.begin_edit(Field::SelectedCinematicMarkerTime);
        editor.edit.as_mut().unwrap().text = "0.5".into();
        editor.commit_edit();
        assert_eq!(editor.cinematic_markers[0].name, "Opening");
        assert_eq!(editor.cinematic_markers[0].time, 0.5);
        assert_eq!(editor.cinematic_markers[1].time, 0.75);
        editor.begin_edit(Field::CinematicMarkerSelection);
        editor.edit.as_mut().unwrap().text = "0".into();
        editor.commit_edit();
        assert_eq!(editor.cinematic_marker_index, Some(0));
        editor.remove_selected_cinematic_marker();
        assert_eq!(editor.cinematic_markers.len(), 1);
        assert_eq!(editor.cinematic_markers[0].time, 0.75);
        editor.remove_cinematic_marker();
        assert_eq!(editor.cinematic_marker_index, None);
    }

    #[test]
    fn cinematic_marker_edits_validate_against_camera_duration() {
        let mut editor = Editor::default();
        editor.capture_camera_key();
        editor.capture_camera_key();
        editor.preview_camera_sequence_at(0.5);
        editor.add_cinematic_marker();
        assert_eq!(editor.cinematic_markers[0].time, 0.5);
        editor.begin_edit(Field::CinematicMarkerName);
        editor.edit.as_mut().unwrap().text = "Door".into();
        editor.commit_edit();
        assert_eq!(editor.cinematic_markers[0].name, "Door");
        editor.begin_edit(Field::CinematicMarkerTime);
        editor.edit.as_mut().unwrap().text = "2".into();
        editor.commit_edit();
        assert_eq!(editor.cinematic_markers[0].time, 0.5);
        editor.begin_edit(Field::CameraSequence(1));
        editor.edit.as_mut().unwrap().text = "0.25".into();
        editor.commit_edit();
        assert_eq!(editor.camera_keys[1].time, 1.);
        editor.remove_cinematic_marker();
        assert!(editor.cinematic_markers.is_empty());
    }

    #[test]
    fn camera_sequence_playback_restores_editor_view() {
        let mut editor = Editor::default();
        editor.camera.position = V3(0., 0., 0.);
        editor.capture_camera_key();
        editor.camera.position = V3(10., 0., 0.);
        editor.capture_camera_key();
        let original = editor.camera;
        editor.toggle_camera_playback();
        editor.advance_camera_playback(0.5);
        assert_eq!(editor.camera.position, V3(5., 0., 0.));
        editor.advance_camera_playback(f64::NAN);
        assert!(editor.camera_playback.is_some());
        editor.advance_camera_playback(0.5);
        assert!(editor.camera_playback.is_none());
        assert_eq!(editor.camera.position, original.position);
        editor.toggle_camera_playback();
        editor.start_play();
        assert!(editor.camera_playback.is_none());
        editor.stop_play();
        assert_eq!(editor.camera.position, original.position);
    }

    #[test]
    fn camera_sequence_numeric_edits_validate_and_scrub() {
        let mut editor = Editor::default();
        editor.camera.position = V3(0., 0., 0.);
        editor.capture_camera_key();
        editor.camera.position = V3(10., 0., 0.);
        editor.capture_camera_key();
        editor.begin_edit(Field::CameraSequence(1));
        editor.edit.as_mut().unwrap().text = "2".into();
        editor.commit_edit();
        assert_eq!(editor.camera_keys[1].time, 2.);
        editor.begin_edit(Field::CameraSequence(2));
        editor.edit.as_mut().unwrap().text = "70".into();
        editor.commit_edit();
        assert_eq!(editor.camera_keys[1].vertical_fov, 70.);
        editor.begin_edit(Field::CameraSequence(1));
        editor.edit.as_mut().unwrap().text = "0".into();
        editor.commit_edit();
        assert_eq!(editor.camera_keys[1].time, 2.);
        editor.begin_edit(Field::CameraSequence(0));
        editor.edit.as_mut().unwrap().text = "1".into();
        editor.commit_edit();
        assert_eq!(editor.camera.position, V3(5., 0., 0.));
        editor.preview_camera_sequence_at(f64::NAN);
        assert_eq!(editor.camera.position, V3(5., 0., 0.));
    }

    #[test]
    fn camera_sequence_editor_round_trip_preserves_state_on_failure() {
        let mut editor = Editor::default();
        editor.capture_camera_key();
        editor.cycle_camera_interpolation();
        let text = editor.encode_camera_sequence().unwrap();
        let mut restored = Editor::default();
        restored.load_camera_sequence(&text).unwrap();
        assert_eq!(restored.camera_keys, editor.camera_keys);
        assert_eq!(restored.camera_interpolation, editor.camera_interpolation);
        assert!(restored.load_camera_sequence("invalid").is_err());
        assert_eq!(restored.encode_camera_sequence().unwrap(), text);
    }

    #[test]
    fn camera_sequence_captures_view_direction_and_previews_midpoint() {
        let mut editor = Editor::default();
        editor.camera.position = V3(0., 0., 0.);
        editor.camera.yaw = 1.2;
        editor.camera.pitch = 0.4;
        let direction = editor.camera.forward();
        editor.capture_camera_key();
        let key = editor.camera_keys[0];
        let rotated = V3::from(key.rotation.rotate_vector([0., 0., 1.]));
        assert!((rotated - direction).length() < 1e-5);
        editor.camera.position = V3(8., 4., 2.);
        editor.capture_camera_key();
        assert_eq!(editor.camera_keys[1].time, 1.);
        editor.cycle_camera_interpolation();
        assert_eq!(
            editor.camera_interpolation,
            gana_runtime::CameraInterpolation::Smooth
        );
        editor.preview_camera_sequence();
        assert_eq!(editor.camera.position, V3(4., 2., 1.));
        assert!((editor.camera.forward() - direction).length() < 1e-5);
        editor.clear_camera_sequence();
        let camera = editor.camera.position;
        editor.preview_camera_sequence();
        assert!(editor.camera_keys.is_empty());
        assert_eq!(editor.camera.position, camera);
    }

    #[test]
    fn scene_camera_can_be_captured_viewed_and_undone() {
        let mut editor = Editor::default();
        let original = editor.camera;
        editor.set_scene_camera(false);
        let authored = editor.scene.scene_camera.unwrap();
        assert_eq!(authored.position, original.position.array());
        editor.camera.position = V3::from([9., 8., 7.]);
        editor.camera.yaw = 0.25;
        editor.view_scene_camera();
        assert_eq!(editor.camera.position, original.position);
        assert_eq!(editor.camera.yaw, original.yaw);
        editor.set_scene_camera(true);
        assert!(editor.scene.scene_camera.is_none());
        editor.undo();
        assert_eq!(editor.scene.scene_camera, Some(authored));
        let play = gana_runtime::PlaySession::new(&editor.scene, [0.; 3]).unwrap();
        let pose = play.scene_camera_pose().unwrap().unwrap();
        assert_eq!(pose.position, authored.position);
    }

    #[test]
    fn scene_camera_numeric_edits_validate_and_undo() {
        let mut editor = Editor::default();
        editor.set_scene_camera(false);
        let original = editor.scene.scene_camera.unwrap();
        editor.begin_edit(Field::SceneCamera(0));
        editor.edit.as_mut().unwrap().text = "12.5".into();
        editor.commit_edit();
        assert_eq!(editor.scene.scene_camera.unwrap().position[0], 12.5);
        editor.begin_edit(Field::SceneCamera(3));
        editor.edit.as_mut().unwrap().text = "90".into();
        editor.commit_edit();
        let rotated = editor.scene.scene_camera.unwrap();
        assert!((rotated.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        editor.begin_edit(Field::SceneCamera(4));
        editor.edit.as_mut().unwrap().text = "91".into();
        editor.commit_edit();
        assert_eq!(editor.scene.scene_camera, Some(rotated));
        editor.undo();
        assert_eq!(editor.scene.scene_camera.unwrap().yaw, original.yaw);
        editor.undo();
        assert_eq!(editor.scene.scene_camera, Some(original));
    }

    #[test]
    fn play_camera_cycles_through_authored_view() {
        let mut editor = Editor::default();
        editor.set_scene_camera(false);
        let camera = editor.scene.scene_camera.unwrap();
        editor.start_play();
        editor.toggle_play_camera();
        assert_eq!(editor.play_rig.mode, gana_runtime::CameraMode::ThirdPerson);
        editor.toggle_play_camera();
        assert_eq!(editor.play_rig.mode, gana_runtime::CameraMode::Scene);
        assert_eq!(editor.camera.position.array(), camera.position);
        assert_eq!(editor.camera.yaw, camera.yaw);
        editor.toggle_play_camera();
        assert_eq!(editor.play_rig.mode, gana_runtime::CameraMode::FirstPerson);
        editor.stop_play();
    }

    #[test]
    fn player_start_is_undoable_and_used_by_play() {
        let mut editor = Editor::default();
        let camera = editor.camera;
        editor.set_player_start(false);
        let start = editor.scene.player_start.unwrap();
        assert_eq!(start.yaw, camera.yaw);
        assert_eq!(
            start.position[1],
            camera.position.1 - editor.play_rig.eye_height
        );
        editor.start_play();
        assert!(editor.play.is_some());
        assert_eq!(editor.camera.yaw, start.yaw);
        editor.stop_play();
        editor.set_player_start(true);
        assert!(editor.scene.player_start.is_none());
        editor.undo();
        assert_eq!(editor.scene.player_start, Some(start));
    }

    #[test]
    fn individual_water_waves_validate_and_support_undo() {
        let mut editor = Editor::default();
        let original = editor.scene.water_waves.clone();
        editor.change_water_wave_count(true);
        assert_eq!(editor.water_wave_index, 2);
        editor.begin_edit(Field::WaterWave(1));
        for ch in "0.75".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(editor.scene.water_waves.waves()[2].wavelength, 0.75);
        let changed = editor.scene.water_waves.clone();
        editor.begin_edit(Field::WaterWave(1));
        for ch in "-1".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(editor.scene.water_waves, changed);
        editor.undo();
        editor.undo();
        assert_eq!(editor.scene.water_waves, original);
        editor.edit_water_waves(2);
        editor.change_water_wave_count(false);
        editor.change_water_wave_count(true);
        assert_eq!(editor.scene.water_waves.waves().len(), 1);
        editor.change_water_wave_count(false);
        assert!(editor.scene.water_waves.waves().is_empty());
    }

    #[test]
    fn water_wave_transforms_are_undoable_and_reject_flat_fields() {
        let mut editor = Editor::default();
        let original = editor.scene.water_waves.clone();
        editor.transform_water_waves(false, true);
        assert!(editor.scene.water_waves.waves()[0].wavelength > original.waves()[0].wavelength);
        let scaled = editor.scene.water_waves.clone();
        editor.transform_water_waves(true, true);
        assert_ne!(editor.scene.water_waves, scaled);
        editor.undo();
        assert_eq!(editor.scene.water_waves, scaled);
        editor.undo();
        assert_eq!(editor.scene.water_waves, original);
        editor.edit_water_waves(2);
        editor.transform_water_waves(true, false);
        assert!(editor.scene.water_waves.waves().is_empty());
    }

    #[test]
    fn water_wave_presets_are_undoable_and_drive_preview() {
        let mut editor = Editor::default();
        editor.add_water();
        editor.edit_water_waves(2);
        editor.toggle_water_preview();
        let flat = editor
            .water_preview
            .as_ref()
            .unwrap()
            .mesh
            .vertices()
            .to_vec();
        editor.edit_water_waves(1);
        assert!(editor.water_preview.is_none());
        editor.toggle_water_preview();
        assert_ne!(editor.water_preview.as_ref().unwrap().mesh.vertices(), flat);
        editor.undo();
        assert!(editor.scene.water_waves.waves().is_empty());
        editor.redo();
        assert_eq!(editor.scene.water_waves.waves().len(), 2);
        let before = editor.scene.water_waves.waves()[0].amplitude;
        editor.edit_water_waves(3);
        assert!(editor.scene.water_waves.waves()[0].amplitude > before);
    }

    #[test]
    fn water_preview_pause_and_step_preserve_scene() {
        let mut editor = Editor::default();
        editor.add_water();
        let scene = editor.scene.clone();
        editor.toggle_water_preview();
        editor.advance_water_preview(0.1);
        editor.toggle_water_preview_pause();
        editor.advance_water_preview(0.1);
        assert_eq!(editor.water_preview.as_ref().unwrap().seconds, 0.1);
        editor.step_water_preview();
        let preview = editor.water_preview.as_ref().unwrap();
        assert!(preview.paused);
        assert!((preview.seconds - (0.1 + 1. / 60.)).abs() < 1e-9);
        assert_eq!(editor.scene, scene);
        editor.toggle_water_preview_pause();
        editor.advance_water_preview(0.1);
        assert!(!editor.water_preview.as_ref().unwrap().paused);
    }

    #[test]
    fn water_preview_is_temporary_and_stops_on_edits() {
        let mut editor = Editor::default();
        editor.toggle_water_preview();
        assert!(editor.water_preview.is_none());
        editor.add_water();
        let scene = editor.scene.clone();
        editor.toggle_water_preview();
        assert!(editor.water_preview.is_some());
        editor.advance_water_preview(0.1);
        assert_eq!(editor.water_preview.as_ref().unwrap().seconds, 0.1);
        assert_eq!(editor.scene, scene);
        editor.advance_water_preview(f64::NAN);
        assert_eq!(editor.water_preview.as_ref().unwrap().seconds, 0.1);
        editor.checkpoint();
        assert!(editor.water_preview.is_none());
    }

    #[test]
    fn water_surface_is_editable_and_undoable() {
        let mut editor = Editor::default();
        let before = editor.scene.clone();
        editor.add_water();
        let index = editor.selected.unwrap();
        assert_eq!(editor.scene.objects[index].name, "Water");
        assert!(editor.scene.water_at([0., 0., 0.]).unwrap().is_some());
        let after = editor.scene.clone();
        editor.undo();
        assert_eq!(editor.scene, before);
        editor.redo();
        assert_eq!(editor.scene, after);
    }

    #[test]
    fn terrain_path_is_applied_once_and_undoable() {
        let mut editor = Editor::default();
        editor.add_terrain();
        let index = editor.selected.unwrap();
        let object = editor.scene.objects[index].id;
        let before = editor.scene.clone();
        editor.start_terrain_path();
        editor.finish_terrain_path();
        assert!(editor.terrain_path.is_some());
        editor.terrain_path.as_mut().unwrap().points = vec![[-5., 2., 0.], [5., 4., 0.]];
        editor.finish_terrain_path();
        assert!(editor.terrain_path.is_none());
        let after = editor.scene.clone();
        assert_ne!(after, before);
        editor.undo();
        assert_eq!(editor.scene, before);
        editor.redo();
        assert_eq!(editor.scene, after);
        editor.start_terrain_path();
        assert_eq!(editor.terrain_path.as_ref().unwrap().object, object);
        editor.cancel_terrain_path();
        assert_eq!(editor.scene, after);
    }

    #[test]
    fn connected_erosion_is_undoable_and_rejects_stale_results() {
        fn fixture() -> Editor {
            let mut bytes = b"P5\n#gana-height-range 0 25\n5 5\n25\n".to_vec();
            bytes.extend(0..25);
            let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
            let mut editor = Editor {
                scene: Scene::default(),
                ..Editor::default()
            };
            let ids = editor
                .scene
                .append_tiled_heightmap("Ground", &map, 3)
                .unwrap();
            editor.selected = editor.scene.objects.iter().position(|o| o.id == ids[0]);
            editor
        }
        fn finish(editor: &mut Editor) {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while editor.poll_connected_erosion() {
                assert!(std::time::Instant::now() < deadline);
                std::thread::yield_now();
            }
        }
        let mut editor = fixture();
        let before = editor.scene.clone();
        editor.start_connected_erosion();
        finish(&mut editor);
        assert_ne!(editor.scene, before);
        let after = editor.scene.clone();
        editor.undo();
        assert_eq!(editor.scene, before);
        editor.redo();
        assert_eq!(editor.scene, after);

        let mut editor = fixture();
        editor.start_connected_erosion();
        editor.scene.objects[0].name.push_str(" changed");
        let changed = editor.scene.clone();
        finish(&mut editor);
        assert_eq!(editor.scene, changed);
        assert!(editor.status.contains("Scene changed"));
        editor.start_connected_erosion();
        editor.cancel_connected_erosion();
        assert!(!editor.poll_connected_erosion());
        assert_eq!(editor.scene, changed);
    }

    #[test]
    fn terrain_erosion_is_instance_local_and_undoable() {
        let mut editor = Editor::default();
        editor.add_terrain();
        editor.terrain_amplitude = 80.;
        editor.terrain_wavelength = 8.;
        editor.generate_terrain_hills();
        let original = editor.selected.unwrap();
        let original_mesh = editor.scene.objects[original].mesh;
        editor.duplicate();
        let copy = editor.selected.unwrap();
        let before = editor.scene.clone();
        editor.erode_terrain();
        assert_eq!(editor.scene.objects[original].mesh, original_mesh);
        assert_ne!(editor.scene.objects[copy].mesh, original_mesh);
        let after = editor.scene.clone();
        editor.undo();
        assert_eq!(editor.scene, before);
        editor.redo();
        assert_eq!(editor.scene, after);
    }

    #[test]
    fn generated_hills_are_instance_local_and_undoable() {
        let mut editor = Editor::default();
        editor.add_terrain();
        let original = editor.selected.unwrap();
        let mesh = editor.scene.objects[original].mesh;
        editor.duplicate();
        let copy = editor.selected.unwrap();
        let before = editor.scene.clone();
        editor.generate_terrain_hills();
        assert_eq!(editor.scene.objects[original].mesh, mesh);
        let generated = editor.scene.objects[copy].mesh.unwrap();
        assert_ne!(Some(generated), mesh);
        assert!(editor
            .scene
            .terrain(generated)
            .unwrap()
            .heights()
            .iter()
            .any(|h| h.abs() > 0.1));
        let after = editor.scene.clone();
        editor.undo();
        assert_eq!(editor.scene, before);
        editor.redo();
        assert_eq!(editor.scene, after);
    }

    #[test]
    fn terrain_noise_controls_apply_to_generation_and_are_bounded() {
        let mut editor = Editor::default();
        for _ in 0..100 {
            editor.adjust_terrain_noise(true, true);
            editor.adjust_terrain_noise(false, true);
        }
        assert_eq!(editor.terrain_amplitude, 1000.);
        assert_eq!(editor.terrain_wavelength, 1_000_000.);
        for _ in 0..100 {
            editor.adjust_terrain_noise(true, false);
            editor.adjust_terrain_noise(false, false);
        }
        assert_eq!(editor.terrain_amplitude, 0.5);
        assert_eq!(editor.terrain_wavelength, 1.);
        editor.add_terrain();
        let index = editor.selected.unwrap();
        editor.generate_terrain_hills();
        let id = editor.scene.objects[index].mesh.unwrap();
        assert!(editor
            .scene
            .terrain(id)
            .unwrap()
            .heights()
            .iter()
            .all(|h| h.abs() <= 0.5));
    }

    #[test]
    fn scatter_respects_slope_and_spacing() {
        let mut editor = Editor::default();
        editor.add_terrain();
        let terrain = editor.selected.unwrap();
        editor.scene.objects[terrain].transform.rotation[2] = 30.;
        editor.add_cube();
        let before = editor.scene.objects.len();
        editor.scatter_slope = 10.;
        editor.scatter_on_terrain();
        assert_eq!(editor.scene.objects.len(), before);
        editor.scatter_slope = 45.;
        editor.scatter_spacing = 100.;
        editor.scatter_on_terrain();
        assert_eq!(editor.scene.objects.len(), before);
        editor.scatter_spacing = 0.;
        editor.scatter_on_terrain();
        assert!(editor.scene.objects.len() > before);
        editor.adjust_scatter_rule(true, false);
        assert_eq!(editor.scatter_slope, 40.);
        editor.adjust_scatter_rule(false, true);
        assert_eq!(editor.scatter_spacing, 0.5);
    }

    #[test]
    fn terrain_layer_images_are_instance_local_and_undoable() {
        let mut editor = Editor::default();
        editor.add_terrain();
        let original_index = editor.selected.unwrap();
        let original = editor.scene.objects[original_index].mesh.unwrap();
        editor.duplicate();
        let index = editor.selected.unwrap();
        editor.start_terrain_paint(1);
        let image = gana_core::Texture::new(1, 1, vec![220, 40, 30, 255]).unwrap();
        editor.set_terrain_layer_texture(Some(image.clone()));
        let changed = editor.scene.objects[index].mesh.unwrap();
        assert_ne!(changed, original);
        assert_eq!(editor.scene.objects[original_index].mesh, Some(original));
        assert_eq!(
            editor.scene.terrain(changed).unwrap().layer_texture(1),
            Some(&image)
        );
        editor.undo();
        assert_eq!(editor.scene.objects[index].mesh, Some(original));
        editor.redo();
        assert_eq!(editor.scene.objects[index].mesh, Some(changed));
        editor.adjust_terrain_tiles(true);
        let tiled = editor.scene.objects[index].mesh.unwrap();
        assert_ne!(tiled, changed);
        assert_eq!(editor.scene.terrain(tiled).unwrap().layer_tiles(), 5);
        editor.undo();
        assert_eq!(editor.scene.objects[index].mesh, Some(changed));
        editor.set_terrain_layer_texture(None);
        assert_eq!(editor.scene.objects[index].mesh, Some(original));
    }

    #[test]
    fn terrain_paint_is_selected_instance_only_and_undoable() {
        let mut editor = Editor::default();
        editor.add_terrain();
        let original_index = editor.selected.unwrap();
        let original = editor.scene.objects[original_index].mesh.unwrap();
        editor.duplicate();
        let index = editor.selected.unwrap();
        editor.start_terrain_paint(2);
        let p = editor.camera.project(V3(3., 0., 3.), 800., 600.).unwrap();
        assert!(editor.sculpt_terrain(p, 800., 600., true));
        assert!(editor.sculpt_terrain(p, 800., 600., false));
        let painted = editor.scene.objects[index].mesh.unwrap();
        assert_ne!(painted, original);
        assert_eq!(editor.scene.objects[original_index].mesh, Some(original));
        assert!(editor
            .scene
            .terrain(painted)
            .unwrap()
            .paint_weights()
            .is_some());
        let saved = gana_core::scene_io::encode(&editor.scene).unwrap();
        assert_eq!(gana_core::scene_io::decode(&saved).unwrap(), editor.scene);
        editor.undo();
        assert_eq!(editor.scene.objects[index].mesh, Some(original));
        editor.redo();
        assert_eq!(editor.scene.objects[index].mesh, Some(painted));
        editor.start_terrain_sculpt(gana_core::BrushMode::Raise);
        assert!(editor.terrain_paint.is_none());
    }

    #[test]
    fn terrain_sculpt_is_selected_instance_only_and_undoable() {
        let mut editor = Editor::default();
        editor.add_terrain();
        let terrain = editor.selected.unwrap();
        let original = editor.scene.objects[terrain].mesh.unwrap();
        editor.duplicate();
        let duplicate = editor.selected.unwrap();
        assert_ne!(terrain, duplicate);
        editor.start_terrain_sculpt(gana_core::BrushMode::Raise);
        let p = editor.camera.project(V3(3., 0., 3.), 800., 600.).unwrap();
        assert!(editor.sculpt_terrain(p, 800., 600., true));
        assert!(editor.sculpt_terrain(p, 800., 600., false));
        let changed = editor.scene.objects[duplicate].mesh.unwrap();
        assert_ne!(original, changed);
        assert_eq!(editor.scene.objects[terrain].mesh, Some(original));
        assert!(
            editor
                .scene
                .terrain(changed)
                .unwrap()
                .sample(3., 3.)
                .unwrap()
                > 0.
        );
        let saved = gana_core::scene_io::encode(&editor.scene).unwrap();
        assert_eq!(gana_core::scene_io::decode(&saved).unwrap(), editor.scene);
        editor.undo();
        assert_eq!(editor.scene.objects[duplicate].mesh, Some(original));
        editor.redo();
        assert_eq!(editor.scene.objects[duplicate].mesh, Some(changed));
    }
    #[test]
    fn generated_lod_is_undoable_and_selected_by_camera_distance() {
        let mut editor = Editor::default();
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        for y in 0..=20 {
            for x in 0..=20 {
                vertices.push([x as f32, y as f32, 0.]);
            }
        }
        for y in 0..20 {
            for x in 0..20 {
                let a = y * 21 + x;
                triangles.extend([[a, a + 1, a + 21], [a + 1, a + 22, a + 21]]);
            }
        }
        let mesh = gana_core::Mesh::new(vertices, triangles).unwrap();
        editor.import_asset(MeshAsset::new("Grid".into(), mesh).unwrap());
        let index = editor.selected.unwrap();
        let base = editor.scene.objects[index].mesh.unwrap();
        editor.generate_lod();
        let low = editor.scene.lod_chains[0].levels[0].mesh;
        let world = editor.scene.world_transforms().unwrap()[index];
        editor.camera.position = V3(10., 10., 0.);
        let mut selector = gana_runtime::MeshLodSelector::default();
        selector.begin_frame();
        assert_eq!(
            selector.select(
                &editor.scene,
                &editor.scene.objects[index],
                world,
                editor.camera.position.array()
            ),
            Some(base)
        );
        editor.camera.position = V3(10., 10., 30.);
        selector.begin_frame();
        assert_eq!(
            selector.select(
                &editor.scene,
                &editor.scene.objects[index],
                world,
                editor.camera.position.array()
            ),
            Some(low)
        );
        editor.undo();
        assert!(editor.scene.lod_chains.is_empty());
        editor.redo();
        assert_eq!(editor.scene.lod_chains[0].levels[0].mesh, low);
        editor.edit_lod_chain(Some(1.5));
        assert_eq!(editor.scene.lod_chains[0].levels[0].min_distance, 30.);
        editor.edit_lod_chain(None);
        assert!(editor.scene.lod_chains.is_empty());
        editor.undo();
        assert_eq!(editor.scene.lod_chains[0].levels[0].min_distance, 30.);
    }
    #[test]
    fn keep_local_parenting_is_available_after_world_pose_rejection() {
        let mut e = Editor::default();
        e.scene.objects[0].transform.scale = [2., 1., 1.];
        e.add_cube();
        e.scene.objects[1].transform.rotation = [0., 0., 45.];
        let before = e.scene.clone();
        e.begin_parent();
        e.apply_parent(Some(1));
        assert_eq!(e.scene, before);
        e.begin_parent_local();
        e.apply_parent(Some(1));
        assert_eq!(e.scene.objects[1].parent, Some(1));
        assert_eq!(e.scene.objects[1].transform, before.objects[1].transform);
        e.clear_parent_local();
        assert_eq!(e.scene.objects[1].parent, None);
        assert_eq!(e.scene.objects[1].transform, before.objects[1].transform);
    }

    #[test]
    fn parenting_preserves_pose_and_undo_restores_scene() {
        let mut e = Editor::default();
        e.scene.objects[0].transform.position = [5., 2., -1.];
        e.scene.objects[0].transform.rotation = [0., 35., 0.];
        e.add_cube();
        let before = e.scene.clone();
        let world = e.scene.world_transforms().unwrap();
        e.begin_parent();
        e.apply_parent(Some(1));
        assert_eq!(e.scene.objects[1].parent, Some(1));
        for (a, b) in world.iter().zip(e.scene.world_transforms().unwrap()) {
            assert!(a
                .matrix()
                .iter()
                .zip(b.matrix())
                .all(|(x, y)| (x - y).abs() < 0.0001));
        }
        e.undo();
        assert_eq!(e.scene, before);
        e.redo();
        assert_eq!(e.scene.objects[1].parent, Some(1));
    }

    #[test]
    fn import_place_and_undo_mesh_instances() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/pyramid.gltf");
        let asset = gana_assets::import_gltf(&path).unwrap();
        let id = asset.id;
        let mut e = Editor::default();
        e.import_asset(asset);
        assert_eq!(e.scene.objects.last().unwrap().mesh, Some(id));
        e.place_asset(id);
        assert_eq!(e.scene.assets.len(), 1);
        assert_eq!(e.scene.objects.len(), 3);
        e.undo();
        assert_eq!(e.scene.objects.len(), 2);
        e.undo();
        assert!(e.scene.assets.is_empty());
        assert_eq!(e.scene.objects.len(), 1);
    }
    #[test]
    fn reimport_source_can_be_undone() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/pyramid.gltf");
        let asset = gana_assets::import_gltf(&path).unwrap();
        let mut e = Editor::default();
        e.import_with_source(asset, Some("pyramid.gltf".into()));
        let before = e.scene.clone();
        let source = e.selected_source().unwrap();
        let other = gana_assets::import_gltf(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples/assets/smooth-sphere.gltf"),
        )
        .unwrap();
        e.reimport_asset(source.id, other, "sphere.gltf".into());
        assert_eq!(e.status, "Source reimported");
        assert_ne!(e.scene, before);
        e.undo();
        assert_eq!(e.scene, before);
        e.redo();
        assert_eq!(e.selected_source().unwrap().path, "sphere.gltf");
    }
    #[test]
    fn placing_prefab_can_be_undone() {
        let mut editor = Editor::default();
        editor.add_cube();
        editor.begin_parent();
        editor.apply_parent(Some(editor.scene.objects[0].id));
        assert_eq!(
            editor.scene.objects[1].parent,
            Some(editor.scene.objects[0].id)
        );
        editor.selected = Some(0);
        let root = editor.scene.objects[0].id;
        let prefab = gana_core::prefab::Prefab::from_scene(&editor.scene, root).unwrap();
        let before = editor.scene.clone();
        editor.place_prefab(&prefab, "tree.gana-prefab".into());
        assert_eq!(editor.status, "Prefab placed");
        assert_eq!(editor.scene.objects.len(), 4);
        editor.undo();
        assert_eq!(editor.scene, before);
        editor.redo();
        assert_eq!(editor.scene.objects.len(), 4);
    }
    #[test]
    fn linked_prefab_duplicate_delete_and_sync_are_undoable() {
        let mut editor = Editor::default();
        let root = editor.scene.objects[0].id;
        let prefab = gana_core::prefab::Prefab::from_scene(&editor.scene, root).unwrap();
        editor.place_prefab(&prefab, "cube.gana-prefab".into());
        let first = editor.selected_prefab_link().unwrap().root;
        editor.duplicate();
        let second = editor.selected_prefab_link().unwrap().root;
        assert_ne!(first, second);
        assert_eq!(editor.scene.prefab_links.len(), 2);
        let index = editor.selected.unwrap();
        editor.scene.objects[index].name = "Local name".into();
        editor.sync_prefab(&prefab, second, true);
        assert_ne!(editor.scene.objects[index].name, "Local name");
        editor.undo();
        assert_eq!(editor.scene.objects[index].name, "Local name");
        editor.selected = Some(index);
        editor.delete();
        assert_eq!(editor.scene.prefab_links.len(), 1);
        editor.undo();
        assert_eq!(editor.scene.prefab_links.len(), 2);
    }
    #[test]
    fn parenting_duplicate_delete_and_undo() {
        let mut e = Editor::default();
        e.add_cube();
        e.begin_parent();
        e.apply_parent(Some(1));
        assert_eq!(e.scene.objects[1].parent, Some(1));
        e.selected = Some(0);
        e.begin_parent();
        e.apply_parent(Some(2));
        assert_eq!(e.scene.objects[0].parent, None);
        e.duplicate();
        assert_eq!(e.scene.objects.len(), 4);
        assert_eq!(e.scene.objects[3].parent, Some(e.scene.objects[2].id));
        e.delete();
        assert_eq!(e.scene.objects.len(), 2);
        e.undo();
        assert_eq!(e.scene.objects.len(), 4);
        assert!(e.scene.world_transforms().is_ok());
    }
    #[test]
    fn moving_child_in_world_space_respects_parent_transform() {
        let mut e = Editor::default();
        e.scene.objects[0].transform.rotation[1] = 90.;
        e.scene.objects[0].transform.scale = [2., 1., 3.];
        e.add_cube();
        e.apply_parent(Some(1));
        let world = e.scene.world_transforms().unwrap();
        let before = V3::from(world[1].translation);
        e.drag = Some(Drag {
            point_light: None,
            is_spot: false,
            radius_per_pixel: None,
            height_per_pixel: None,
            plane_move: None,
            axis: 0,
            start: (0., 0.),
            direction: (1., 0.),
            original: e.scene.clone(),
            transform: e.scene.objects[1].transform.clone(),
            parent_inverse: world[0].inverse().unwrap(),
            world_position: before,
        });
        e.drag_gizmo((100., 0.));
        let after = V3::from(e.scene.world_transforms().unwrap()[1].translation);
        assert!(after.0 > before.0);
        assert!((after.1 - before.1).abs() < 0.0001 && (after.2 - before.2).abs() < 0.0001);
    }
    #[test]
    fn command_search_and_navigation() {
        let mut palette = Palette::default();
        assert_eq!(palette.matches().len(), COMMANDS.len());
        palette.step(-1);
        assert_eq!(palette.current(), Some(Command::ResetLayout));
        palette.input('s');
        palette.input('n');
        assert_eq!(palette.current(), Some(Command::ToggleSnap));
        palette.input('\u{8}');
        palette.input('z');
        assert!(palette.current().is_none());
    }
    #[test]
    fn lighting_edits_work_without_selection_and_can_be_undone() {
        let mut e = Editor {
            selected: None,
            ..Editor::default()
        };
        e.show_lighting();
        let original = e.scene.lighting;
        e.begin_edit(Field::Lighting(3));
        for ch in "2.5".chars() {
            e.edit_char(ch);
        }
        e.commit_edit();
        assert_eq!(e.scene.lighting.intensity, 2.5);
        e.undo();
        assert_eq!(e.scene.lighting, original);
        e.redo();
        e.reset_lighting();
        assert_eq!(e.scene.lighting, original);
        e.begin_edit(Field::Lighting(4));
        e.edit_char('9');
        e.commit_edit();
        assert_eq!(e.scene.lighting, original);
    }
    #[test]
    fn point_light_gizmo_moves_snaps_and_undoes() {
        let mut editor = Editor::default();
        editor.add_point_light();
        let original = editor.scene.clone();
        editor.snap = true;
        let (center, ends) = editor.gizmo(800., 600.).unwrap();
        let handle = ((center.0 + ends[0].0) * 0.5, (center.1 + ends[0].1) * 0.5);
        assert!(editor.start_gizmo(handle, 800., 600.));
        editor.drag_gizmo((handle.0 + 150., handle.1));
        editor.finish_gizmo(false);
        assert_ne!(
            editor.scene.point_lights[0].position,
            original.point_lights[0].position
        );
        assert_eq!(editor.scene.point_lights[0].position[0].fract(), 0.);
        assert_eq!(editor.scene.objects, original.objects);
        editor.undo();
        assert_eq!(editor.scene, original);
    }

    #[test]
    fn spot_light_aims_at_world_selection_and_undoes() {
        let mut editor = Editor::default();
        editor.add_spot_light();
        editor.scene.spot_lights[0].point.position = [2., 3., 1.];
        let original = editor.scene.clone();
        editor.aim_spot_at_selection();
        let light = editor.scene.spot_lights[0];
        let target = editor.scene.world_transforms().unwrap()[0].translation;
        let expected = (V3::from(target) - V3::from(light.point.position)).unit();
        assert!((V3::from(light.direction) - expected).length() < 0.0001);
        editor.undo();
        assert_eq!(editor.scene, original);
        editor.selected = None;
        editor.aim_spot_at_selection();
        assert_eq!(editor.scene, original);
    }

    #[test]
    fn spot_light_handles_preserve_cone_and_undo() {
        let mut editor = Editor::default();
        editor.add_spot_light();
        let original = editor.scene.clone();
        let (x, y) = editor.point_height_handle(800., 600.).unwrap();
        assert!(editor.start_gizmo((x + 20., y + 10.), 800., 600.));
        editor.drag_gizmo((x + 20., y - 30.));
        editor.finish_gizmo(false);
        assert!(
            editor.scene.spot_lights[0].point.position[1]
                > original.spot_lights[0].point.position[1]
        );
        assert_eq!(
            editor.scene.spot_lights[0].direction,
            original.spot_lights[0].direction
        );
        editor.undo();
        assert_eq!(editor.scene, original);
    }

    #[test]
    fn spot_light_edits_validate_and_undo() {
        let mut editor = Editor::default();
        editor.add_spot_light();
        let original = editor.scene.clone();
        editor.begin_edit(Field::SpotLight(12));
        editor.edit.as_mut().unwrap().text = "10".into();
        editor.commit_edit();
        assert_eq!(editor.scene, original);
        editor.begin_edit(Field::SpotLight(11));
        editor.edit.as_mut().unwrap().text = "10".into();
        editor.commit_edit();
        assert_eq!(editor.scene.spot_lights[0].inner_angle, 10.);
        editor.undo();
        assert_eq!(editor.scene, original);
        editor.delete_spot_light();
        assert!(editor.scene.spot_lights.is_empty());
        editor.undo();
        assert_eq!(editor.scene, original);
        editor.show_spot_lights();
        assert_eq!(editor.spot_light_index, Some(0));
        assert!(editor.point_light_index.is_none());
    }

    #[test]
    fn point_light_move_handle_preserves_height_and_undoes() {
        let mut editor = Editor::default();
        editor.add_point_light();
        let original = editor.scene.clone();
        editor.snap = true;
        let (x, y) = editor.point_move_handle(800., 600.).unwrap();
        assert!(editor.start_gizmo((x + 20., y + 10.), 800., 600.));
        editor.drag_gizmo((x + 120., y - 70.));
        editor.finish_gizmo(false);
        let position = editor.scene.point_lights[0].position;
        assert_ne!(position, original.point_lights[0].position);
        assert_eq!(position[1], original.point_lights[0].position[1]);
        assert_eq!(position[0].fract(), 0.);
        assert_eq!(position[2].fract(), 0.);
        editor.undo();
        assert_eq!(editor.scene, original);
    }

    #[test]
    fn point_light_height_handle_moves_vertically_and_undoes() {
        let mut editor = Editor::default();
        editor.add_point_light();
        let original = editor.scene.clone();
        let (x, y) = editor.point_height_handle(800., 600.).unwrap();
        assert!(editor.start_gizmo((x + 20., y + 10.), 800., 600.));
        editor.drag_gizmo((x + 20., y - 30.));
        editor.finish_gizmo(false);
        let position = editor.scene.point_lights[0].position;
        assert!(position[1] > original.point_lights[0].position[1]);
        assert_eq!(position[0], original.point_lights[0].position[0]);
        assert_eq!(position[2], original.point_lights[0].position[2]);
        editor.undo();
        assert_eq!(editor.scene, original);
    }

    #[test]
    fn point_light_height_handle_snaps_and_cancels() {
        let mut editor = Editor::default();
        editor.add_point_light();
        let original = editor.scene.clone();
        editor.snap = true;
        let (x, y) = editor.point_height_handle(800., 600.).unwrap();
        assert!(editor.start_gizmo((x + 20., y + 10.), 800., 600.));
        editor.drag_gizmo((x + 20., y - 80.));
        assert_eq!(editor.scene.point_lights[0].position[1].fract(), 0.);
        editor.finish_gizmo(true);
        assert_eq!(editor.scene, original);
    }

    #[test]
    fn point_light_radius_handle_is_undoable() {
        let mut editor = Editor::default();
        editor.add_point_light();
        let original = editor.scene.clone();
        let (_, handle) = editor.point_radius_handle(800., 600.).unwrap();
        assert!(editor.start_gizmo(handle, 800., 600.));
        editor.drag_gizmo((handle.0 + 40., handle.1));
        editor.finish_gizmo(false);
        assert!(editor.scene.point_lights[0].radius > original.point_lights[0].radius);
        assert_eq!(
            editor.scene.point_lights[0].position,
            original.point_lights[0].position
        );
        editor.undo();
        assert_eq!(editor.scene, original);
    }

    #[test]
    fn point_light_selection_and_cancel_preserve_scene() {
        let mut editor = Editor::default();
        editor.add_point_light();
        editor.add_point_light();
        editor.scene.point_lights[0].position = [-2., 2., 0.];
        editor.scene.point_lights[1].position = [2., 2., 0.];
        let original = editor.scene.clone();
        let p = editor
            .camera
            .project(V3::from(original.point_lights[0].position), 800., 600.)
            .unwrap();
        assert!(editor.pick_point_light(p, 800., 600.));
        assert_eq!(editor.point_light_index, Some(0));
        let (center, ends) = editor.gizmo(800., 600.).unwrap();
        let handle = ((center.0 + ends[0].0) * 0.5, (center.1 + ends[0].1) * 0.5);
        assert!(editor.start_gizmo(handle, 800., 600.));
        editor.drag_gizmo((handle.0 + 100., handle.1));
        editor.finish_gizmo(true);
        assert_eq!(editor.scene, original);
    }

    #[test]
    fn point_light_edits_and_removal_support_undo() {
        let mut e = Editor::default();
        e.add_point_light();
        e.begin_edit(Field::PointLight(6));
        e.edit.as_mut().unwrap().text = "20".into();
        e.commit_edit();
        assert_eq!(e.scene.point_lights[0].intensity, 20.);
        e.begin_edit(Field::PointLight(7));
        e.edit.as_mut().unwrap().text = "0".into();
        e.commit_edit();
        assert_eq!(e.scene.point_lights[0].radius, 10.);
        e.delete_point_light();
        assert!(e.scene.point_lights.is_empty());
        e.undo();
        assert_eq!(e.scene.point_lights[0].intensity, 20.);
    }

    #[test]
    fn exposure_edits_validate_and_survive_light_changes_and_undo() {
        let mut e = Editor::default();
        e.begin_edit(Field::Lighting(5));
        e.edit.as_mut().unwrap().text = "2".into();
        e.commit_edit();
        assert_eq!(e.scene.lighting.exposure, 2.);
        e.begin_edit(Field::Lighting(3));
        e.edit.as_mut().unwrap().text = "3".into();
        e.commit_edit();
        assert_eq!(e.scene.lighting.exposure, 2.);
        e.begin_edit(Field::Lighting(5));
        e.edit.as_mut().unwrap().text = "99".into();
        e.commit_edit();
        assert_eq!(e.scene.lighting.exposure, 2.);
        e.undo();
        e.undo();
        assert_eq!(e.scene.lighting.exposure, 0.);
    }

    #[test]
    fn render_quality_presets_and_scale_are_undoable() {
        let mut e = Editor::default();
        let original = e.scene.post_processing;
        e.set_render_quality(gana_core::RenderQuality::Performance);
        assert_eq!(e.scene.post_processing.render_scale, 0.75);
        e.begin_edit(Field::PostProcessing(2));
        e.edit.as_mut().unwrap().text = "0.6".into();
        e.commit_edit();
        assert_eq!(e.scene.post_processing.render_scale, 0.6);
        e.begin_edit(Field::PostProcessing(2));
        e.edit.as_mut().unwrap().text = "2".into();
        e.commit_edit();
        assert_eq!(e.scene.post_processing.render_scale, 0.6);
        e.undo();
        e.undo();
        assert_eq!(e.scene.post_processing, original);
    }

    #[test]
    fn post_processing_edits_validate_and_undo() {
        let mut e = Editor::default();
        e.show_post_processing();
        assert!(e.post_view);
        e.toggle_bloom();
        assert!(!e.scene.post_processing.bloom);
        e.begin_edit(Field::PostProcessing(1));
        e.edit.as_mut().unwrap().text = "1.5".into();
        e.commit_edit();
        assert_eq!(e.scene.post_processing.strength, 1.5);
        e.begin_edit(Field::PostProcessing(0));
        e.edit.as_mut().unwrap().text = "NaN".into();
        e.commit_edit();
        assert_eq!(e.scene.post_processing.threshold, 0.8);
        e.undo();
        assert_eq!(e.scene.post_processing.strength, 0.6);
        e.undo();
        assert!(e.scene.post_processing.bloom);
        e.show_environment();
        assert!(!e.post_view);
    }

    #[test]
    fn environment_edits_survive_light_changes_and_undo() {
        let mut e = Editor::default();
        e.show_environment();
        assert!(e.environment_view);
        e.set_environment(gana_core::EnvironmentLighting::sunset());
        e.begin_edit(Field::Lighting(3));
        e.edit.as_mut().unwrap().text = "3".into();
        e.commit_edit();
        assert_eq!(
            e.scene.lighting.environment,
            gana_core::EnvironmentLighting::sunset()
        );
        e.begin_edit(Field::Environment(6));
        e.edit.as_mut().unwrap().text = "9".into();
        e.commit_edit();
        assert_eq!(e.scene.lighting.environment.reflection, 1.);
        e.begin_edit(Field::Environment(6));
        e.edit.as_mut().unwrap().text = "2".into();
        e.commit_edit();
        assert_eq!(e.scene.lighting.environment.reflection, 2.);
        e.undo();
        assert_eq!(e.scene.lighting.environment.reflection, 1.);
        e.show_lighting();
        assert!(!e.environment_view);
    }

    #[test]
    fn reflection_probe_inspector_validates_and_undoes() {
        let mut editor = Editor {
            outline_selected: Some(crate::scene_outline::Item::Environment),
            ..Default::default()
        };
        assert!(crate::details::rows(&editor).iter().any(|row| matches!(
            row,
            crate::details::Row::Action(_, crate::details::Action::AddReflectionProbe)
        )));
        editor.add_reflection_probe();
        assert!(crate::details::rows(&editor).iter().any(|row| matches!(
            row,
            crate::details::Row::Property(_, _, Field::ReflectionProbe(0))
        )));
        editor.begin_edit(Field::ReflectionProbe(0));
        editor.edit.as_mut().unwrap().text = "7".into();
        editor.commit_edit();
        assert_eq!(editor.scene.reflection_probe.unwrap().center[0], 7.);
        editor.begin_edit(Field::ReflectionProbe(3));
        editor.edit.as_mut().unwrap().text = "0".into();
        editor.commit_edit();
        assert_eq!(editor.scene.reflection_probe.unwrap().half_extents[0], 10.);
        editor.remove_reflection_probe();
        assert!(editor.scene.reflection_probe.is_none());
        editor.undo();
        assert_eq!(editor.scene.reflection_probe.unwrap().center[0], 7.);
    }

    #[test]
    fn fog_edit_validates_and_undoes() {
        let mut e = Editor::default();
        e.show_fog();
        assert!(e.environment_view && e.fog_view);
        e.begin_edit(Field::Fog(3));
        e.edit.as_mut().unwrap().text = "0.02".into();
        e.commit_edit();
        assert_eq!(e.scene.lighting.fog.density, 0.02);
        e.begin_edit(Field::Fog(3));
        e.edit.as_mut().unwrap().text = "NaN".into();
        e.commit_edit();
        assert_eq!(e.scene.lighting.fog.density, 0.02);
        e.undo();
        assert_eq!(e.scene.lighting.fog.density, 0.);
    }

    #[test]
    fn weather_keys_edit_preview_and_undo() {
        let mut e = Editor::default();
        e.show_weather();
        e.begin_edit(Field::Weather(4));
        e.edit.as_mut().unwrap().text = "0.8".into();
        e.commit_edit();
        assert_eq!(e.preview_weather().unwrap().cloud, 0.8);
        assert_eq!(e.preview_lighting().cloud_coverage, 0.8);
        e.weather_action(2);
        assert_eq!(e.scene.weather.as_ref().unwrap().keys().len(), 2);
        e.weather_action(3);
        assert_eq!(e.scene.weather.as_ref().unwrap().keys().len(), 1);
        e.undo();
        assert_eq!(e.scene.weather.as_ref().unwrap().keys().len(), 2);
    }

    #[test]
    fn shadow_toggle_survives_light_edits_and_undo() {
        let mut e = Editor::default();
        e.toggle_shadows();
        assert!(!e.scene.lighting.shadows);
        e.set_shadow_quality(gana_core::ShadowQuality::High);
        e.begin_edit(Field::Lighting(3));
        e.edit_char('2');
        e.commit_edit();
        assert!(!e.scene.lighting.shadows);
        assert_eq!(
            e.scene.lighting.shadow_quality,
            gana_core::ShadowQuality::High
        );
        assert_eq!(e.scene.lighting.intensity, 2.);
        e.undo();
        assert!(!e.scene.lighting.shadows);
        e.undo();
        assert_eq!(
            e.scene.lighting.shadow_quality,
            gana_core::ShadowQuality::Medium
        );
        e.undo();
        assert!(e.scene.lighting.shadows);
        e.redo();
        assert!(!e.scene.lighting.shadows);
        e.reset_lighting();
        assert!(e.scene.lighting.shadows);
    }
    #[test]
    fn snapping_applies_to_drag_and_cancel_restores_scene() {
        let mut e = Editor {
            mode: Mode::Rotate,
            ..Editor::default()
        };
        e.toggle_snap();
        let original = e.scene.clone();
        e.drag = Some(Drag {
            point_light: None,
            is_spot: false,
            radius_per_pixel: None,
            height_per_pixel: None,
            plane_move: None,
            axis: 1,
            start: (0., 0.),
            direction: (1., 0.),
            transform: original.objects[0].transform.clone(),
            original: original.clone(),
            parent_inverse: Affine::default(),
            world_position: V3(0., 0.5, 0.),
        });
        e.drag_gizmo((30., 0.));
        assert_eq!(e.scene.objects[0].transform.rotation[1], 15.);
        e.finish_gizmo(true);
        assert_eq!(e.scene, original);
        assert_eq!(snap_value(-1.6, 1.), -2.);
    }
    #[test]
    fn edits_can_be_undone_and_redone() {
        let mut e = Editor::default();
        e.add_cube();
        assert_eq!(e.scene.objects.len(), 2);
        e.undo();
        assert_eq!(e.scene.objects.len(), 1);
        e.redo();
        assert_eq!(e.scene.objects.len(), 2);
    }
    #[test]
    fn invalid_scale_is_rejected() {
        let mut e = Editor::default();
        e.begin_edit(Field::Value(2, 0));
        e.edit_char('-');
        e.edit_char('1');
        e.commit_edit();
        assert_eq!(e.scene.objects[0].transform.scale[0], 1.);
    }
    #[test]
    fn material_picker_color_is_validated_and_undoable() {
        let mut e = Editor::default();
        e.set_material_color([0.2, 0.4, 0.6]);
        assert_eq!(
            e.scene.objects[0].material.unwrap().base_color,
            [0.2, 0.4, 0.6, 1.]
        );
        e.set_material_color([f32::NAN, 0., 0.]);
        assert_eq!(e.scene.objects[0].material.unwrap().base_color[0], 0.2);
        e.undo();
        assert!(e.scene.objects[0].material.is_none());
    }
    #[test]
    fn material_override_can_be_edited_reset_and_undone() {
        let mut e = Editor::default();
        e.begin_edit(Field::Material(0));
        for ch in "0.2".chars() {
            e.edit_char(ch);
        }
        e.commit_edit();
        assert_eq!(e.scene.objects[0].material.unwrap().base_color[0], 0.2);
        e.reset_material();
        assert!(e.scene.objects[0].material.is_none());
        e.undo();
        assert_eq!(e.scene.objects[0].material.unwrap().base_color[0], 0.2);
        e.begin_edit(Field::Material(4));
        for ch in "2".chars() {
            e.edit_char(ch);
        }
        e.commit_edit();
        assert_eq!(e.scene.objects[0].material.unwrap().roughness, 0.7);
    }
    #[test]
    fn editing_material_preserves_emission_and_undoes_emission_changes() {
        let mut e = Editor::default();
        e.begin_edit(Field::Material(6));
        for ch in "0.5".chars() {
            e.edit_char(ch);
        }
        e.commit_edit();
        assert_eq!(e.scene.objects[0].material.unwrap().emissive, [0.5, 0., 0.]);
        e.begin_edit(Field::Material(4));
        for ch in "0.2".chars() {
            e.edit_char(ch);
        }
        e.commit_edit();
        assert_eq!(e.scene.objects[0].material.unwrap().emissive, [0.5, 0., 0.]);
        e.undo();
        e.undo();
        assert!(e.scene.objects[0].material.is_none());
    }
    #[test]
    fn asset_search_filters_and_resets_scroll_without_editing_scene() {
        let mut editor = Editor::default();
        for (name, size) in [("Rock Large", 1.), ("Rock Small", 2.), ("Tree", 3.)] {
            let mesh = gana_core::Mesh::new(
                vec![[0., 0., 0.], [size, 0., 0.], [0., 1., 0.]],
                vec![[0, 1, 2]],
            )
            .unwrap();
            let asset = MeshAsset::new(name.into(), mesh).unwrap();
            editor.scene.add_asset(asset).unwrap();
        }
        let scene = editor.scene.clone();
        editor.asset_scroll = 2;
        editor.begin_edit(Field::AssetSearch);
        for ch in "ROCK small".chars() {
            editor.edit_char(ch);
        }
        editor.commit_edit();
        assert_eq!(editor.asset_indices().collect::<Vec<_>>(), vec![1]);
        assert_eq!(editor.asset_scroll, 0);
        assert_eq!(editor.scene, scene);
        editor.begin_edit(Field::AssetSearch);
        editor.edit_char('\u{8}');
        editor.commit_edit();
        assert_eq!(editor.asset_indices().count(), 3);
    }

    #[test]
    fn embedded_audio_can_be_shared_and_undone() {
        let mut editor = Editor::default();
        editor
            .attach_audio(gana_core::AudioClip::new(8_000, 1, vec![0.5]).unwrap())
            .unwrap();
        let original = editor.scene.clone();
        editor.add_cube();
        let before = editor.scene.clone();
        editor.next_embedded_audio();
        assert_eq!(editor.scene.audio_clips.len(), 1);
        assert_eq!(editor.scene.audio_emitters.len(), 2);
        assert_eq!(
            editor.scene.audio_emitters[0].clip,
            editor.scene.audio_emitters[1].clip
        );
        editor.scene.validate_audio().unwrap();
        editor.undo();
        assert_eq!(editor.scene, before);
        assert_eq!(editor.scene.audio_clips, original.audio_clips);
    }

    #[test]
    fn switching_embedded_audio_preserves_settings_and_prunes_unused_clips() {
        let mut editor = Editor::default();
        editor
            .attach_audio(gana_core::AudioClip::new(8_000, 1, vec![0.5]).unwrap())
            .unwrap();
        editor.add_cube();
        editor
            .attach_audio(gana_core::AudioClip::new(8_000, 1, vec![0.25]).unwrap())
            .unwrap();
        editor.edit_audio(1);
        let before = editor.scene.clone();
        editor.next_embedded_audio();
        assert!(editor.scene.audio_emitters[1].looping);
        assert_eq!(
            editor.scene.audio_emitters[0].clip,
            editor.scene.audio_emitters[1].clip
        );
        assert_eq!(editor.scene.audio_clips.len(), 1);
        editor.undo();
        assert_eq!(editor.scene, before);
    }

    #[test]
    fn selected_audio_preview_resolves_embedded_clip() {
        let mut editor = Editor::default();
        assert!(editor.selected_audio_clip().is_none());
        editor
            .attach_audio(gana_core::AudioClip::new(8_000, 1, vec![0.2; 8]).unwrap())
            .unwrap();
        let (clip, emitter) = editor.selected_audio_clip().unwrap();
        assert_eq!(clip.frames(), 8);
        assert_eq!(emitter.clip, editor.scene.audio_clips[0].id);
        editor.edit_audio(3);
        assert!(editor.selected_audio_clip().is_none());
    }

    #[test]
    fn audio_inspector_requires_selection_and_closes_on_pick() {
        let mut editor = Editor {
            selected: None,
            ..Default::default()
        };
        editor.show_audio_inspector();
        assert!(!editor.audio_view);
        editor.selected = Some(0);
        editor.show_audio_inspector();
        assert!(editor.audio_view);
        assert!(!editor.material_view && !editor.lighting_view);
        editor.pick((0., 0.), 800., 600.);
        assert!(!editor.audio_view);
    }

    #[test]
    fn audio_zone_values_validate_and_undo() {
        let mut editor = Editor::default();
        editor.edit_audio_zone(None);
        let original = editor.scene.audio_zones[0];
        editor.begin_edit(Field::AudioZone(2));
        editor.edit_char('0');
        editor.commit_edit();
        assert_eq!(editor.scene.audio_zones[0].wet, 0.);
        editor.undo();
        assert_eq!(editor.scene.audio_zones[0], original);
        editor.begin_edit(Field::AudioZone(1));
        editor.edit_char('1');
        editor.commit_edit();
        assert_eq!(editor.scene.audio_zones[0], original);
    }

    #[test]
    fn batch_hlod_bake_updates_nested_groups_in_one_undo_step() {
        let mut editor = Editor::default();
        let proxy = editor
            .scene
            .add_asset(
                MeshAsset::new(
                    "Placeholder".into(),
                    gana_core::Mesh::new(
                        vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
                        vec![[0, 1, 2]],
                    )
                    .unwrap(),
                )
                .unwrap(),
            )
            .unwrap();
        let root = editor.scene.objects[0].id;
        let mut child = editor.scene.objects[0].clone();
        child.id = root + 1;
        child.parent = Some(root);
        let child_id = child.id;
        editor.scene.objects.push(child);
        editor.hlod_groups = vec![
            gana_runtime::HlodGroup {
                id: 1,
                parent: None,
                objects: vec![root],
                proxy_mesh: proxy,
                transform: Transform::default(),
                min_distance: 100.,
            },
            gana_runtime::HlodGroup {
                id: 2,
                parent: Some(1),
                objects: vec![child_id],
                proxy_mesh: proxy,
                transform: Transform::default(),
                min_distance: 50.,
            },
        ];
        let original = editor.hlod_groups.clone();
        editor.bake_all_hlod();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while editor.poll_hlod_bake() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let baked = editor.hlod_groups.clone();
        assert_ne!(baked[0].proxy_mesh, proxy);
        assert_ne!(baked[1].proxy_mesh, proxy);
        editor.undo();
        assert_eq!(editor.hlod_groups, original);
        editor.redo();
        assert_eq!(editor.hlod_groups, baked);
        editor.hlod_groups[1].parent = Some(999);
        let scene = editor.scene.clone();
        let groups = editor.hlod_groups.clone();
        editor.bake_all_hlod();
        while editor.poll_hlod_bake() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(editor.scene, scene);
        assert_eq!(editor.hlod_groups, groups);
    }

    #[test]
    fn background_hlod_bake_preserves_edits_and_cancellation() {
        let mut editor = Editor::default();
        let mesh = gana_core::Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let proxy = editor
            .scene
            .add_asset(MeshAsset::new("Proxy".into(), mesh).unwrap())
            .unwrap();
        let id = editor.scene.objects[0].id;
        editor.hlod_groups.push(gana_runtime::HlodGroup {
            id: 1,
            parent: None,
            objects: vec![id],
            proxy_mesh: proxy,
            transform: Default::default(),
            min_distance: 50.,
        });
        editor.bake_all_hlod();
        editor.scene.objects[0].name = "Edited while baking".into();
        let expected = editor.scene.clone();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while editor.poll_hlod_bake() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(editor.scene, expected);
        assert!(editor.status.contains("changed during baking"));
        editor.bake_all_hlod();
        editor.cancel_hlod_bake();
        assert!(!editor.poll_hlod_bake());
        assert_eq!(editor.scene, expected);
    }

    #[test]
    fn simplified_hlod_bake_is_undoable_and_rejects_unreducible_meshes() {
        let mut editor = Editor::default();
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        for y in 0..=20 {
            for x in 0..=20 {
                vertices.push([x as f32, y as f32, 0.]);
            }
        }
        for y in 0..20 {
            for x in 0..20 {
                let a = y * 21 + x;
                triangles.extend([[a, a + 1, a + 21], [a + 1, a + 22, a + 21]]);
            }
        }
        let mesh = gana_core::Mesh::new(vertices, triangles).unwrap();
        let id = editor
            .scene
            .add_asset(MeshAsset::new("Grid".into(), mesh).unwrap())
            .unwrap();
        editor.scene.objects[0].mesh = Some(id);
        let mut child = editor.scene.objects[0].clone();
        child.id = 2;
        child.parent = Some(1);
        child.transform.position[0] = 30.;
        editor.scene.objects.push(child);
        editor.create_hlod();
        let original = editor.hlod_groups[0].proxy_mesh;
        editor.bake_hlod(true);
        let baked = editor.hlod_groups[0].proxy_mesh;
        assert_ne!(baked, original);
        assert!(editor.scene.asset(baked).unwrap().mesh.triangles().len() < 1600);
        editor.undo();
        assert_eq!(editor.hlod_groups[0].proxy_mesh, original);
        editor.redo();
        assert_eq!(editor.hlod_groups[0].proxy_mesh, baked);
        editor.scene.objects[0].mesh = None;
        editor.scene.objects[1].mesh = None;
        let before = editor.hlod_groups.clone();
        editor.bake_hlod(true);
        assert_eq!(editor.hlod_groups, before);
    }

    #[test]
    fn picking_initial_cube() {
        let mut e = Editor::default();
        let p = e.camera.project(V3(0., 0.5, 0.), 800., 600.).unwrap();
        e.selected = None;
        e.pick(p, 800., 600.);
        assert_eq!(e.selected, Some(0));
    }
}
