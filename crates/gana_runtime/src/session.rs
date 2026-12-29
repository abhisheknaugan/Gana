use crate::TerrainCollision;
use crate::TriggerEvent;
use crate::{
    BoxCollider, BoxDynamics, Character, CollisionWorld, DynamicBox, FixedClock, InputMap, StepPlan,
};
use crate::{Graph, GraphEvent, GraphState, Program};
use gana_core::Scene;
use std::borrow::Cow;
use std::collections::{HashSet, VecDeque};
use std::io::Read as _;
use std::sync::Arc;

const MAX_PENDING_TRIGGERS: usize = 65_536;
const MAX_UI_EVENTS: usize = 1024;

struct PlayCheckpoint<'a> {
    header: String,
    game: crate::save_game::GamePayload<'a>,
    sections: Vec<(&'static str, Cow<'a, str>)>,
}

struct DecodedPlay {
    prefix: String,
    sections: String,
    changes: crate::WorldChanges,
    behavior: Option<String>,
}

/// A verified origin checkpoint with world changes decoded from the slot stream.
pub struct PreparedOriginCheckpoint {
    info: crate::save_game::SaveInfo,
    origin: gana_core::WorldOrigin,
    play: DecodedPlay,
}

fn read_play_checkpoint(
    reader: &mut dyn std::io::BufRead,
    world_id: u128,
    catalog: &gana_core::WorldCellCatalog,
) -> Result<DecodedPlay, String> {
    use crate::save_game::{checkpoint_line, checkpoint_section, read_game_payload};
    let mut prefix = checkpoint_line(reader)?;
    if !matches!(
        prefix.as_str(),
        "gana-play-checkpoint 1\n"
            | "gana-play-checkpoint 2\n"
            | "gana-play-checkpoint 3\n"
            | "gana-play-checkpoint 4\n"
    ) {
        return Err("Invalid play checkpoint".into());
    }
    prefix.push_str(&checkpoint_line(reader)?);
    let (changes, behavior) = checkpoint_section(reader, "game", |section| {
        read_game_payload(section, world_id, catalog)
    })?;
    let mut sections = String::new();
    reader
        .read_to_string(&mut sections)
        .map_err(|e| e.to_string())?;
    Ok(DecodedPlay {
        prefix,
        sections,
        changes,
        behavior,
    })
}

fn read_origin_checkpoint(
    reader: &mut dyn std::io::BufRead,
    world_id: u128,
    catalog: &gana_core::WorldCellCatalog,
) -> Result<(gana_core::WorldOrigin, DecodedPlay), String> {
    use crate::save_game::{checkpoint_line, checkpoint_section};
    if checkpoint_line(reader)? != "gana-origin-play 1\n" {
        return Err("Invalid origin play checkpoint".into());
    }
    let origin = checkpoint_section(reader, "origin", |section| {
        let mut text = String::new();
        section
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        gana_core::WorldOrigin::decode_checkpoint(&text)
    })?;
    let play = checkpoint_section(reader, "play", |section| {
        read_play_checkpoint(section, world_id, catalog)
    })?;
    if !reader.fill_buf().map_err(|e| e.to_string())?.is_empty() {
        return Err("Unexpected origin play checkpoint data".into());
    }
    Ok((origin, play))
}

fn read_origin_slot(
    store: &crate::SaveStore,
    slot: &str,
    recovery: crate::SaveRecovery,
    world_id: u128,
    catalog: &gana_core::WorldCellCatalog,
    migrate: impl FnMut(u32, &[u8]) -> Result<Vec<u8>, String>,
) -> Result<
    (
        crate::save_game::SaveInfo,
        gana_core::WorldOrigin,
        DecodedPlay,
    ),
    String,
> {
    store.read_verified(
        slot,
        recovery,
        |reader, info| {
            let (origin, play) = read_origin_checkpoint(reader, world_id, catalog)?;
            Ok((info, origin, play))
        },
        migrate,
    )
}

impl PlayCheckpoint<'_> {
    fn len(&self) -> u64 {
        self.header.len() as u64
            + format!("game {}\n", self.game.len()).len() as u64
            + self.game.len()
            + self
                .sections
                .iter()
                .map(|(label, data)| {
                    format!("{label} {}\n", data.len()).len() as u64 + data.len() as u64
                })
                .sum::<u64>()
    }

    fn write_to(&self, writer: &mut (impl std::io::Write + ?Sized)) -> std::io::Result<()> {
        writer.write_all(self.header.as_bytes())?;
        writeln!(writer, "game {}", self.game.len())?;
        self.game.write_to(writer)?;
        for (label, data) in &self.sections {
            writeln!(writer, "{label} {}", data.len())?;
            writer.write_all(data.as_bytes())?;
        }
        Ok(())
    }
}

/// TriggerEvent::other for the play-session character, which has no scene object ID.
pub const PLAYER_TRIGGER_ID: u64 = 0;

/// Authored cell retained for a body that has moved beyond that cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StreamedBodyMigration {
    pub id: u64,
    pub source: gana_core::CellCoord,
    pub position: [f32; 3],
}

/// Caller-owned spatial state associated with a play session's local frame.
/// Effects are shifted on restore, but their playback time is not rewound.
pub struct CheckpointFrame<'a> {
    pub origin: &'a mut gana_core::WorldOrigin,
    pub particles: Option<&'a mut crate::SceneParticles>,
    pub audio: Option<&'a mut crate::SceneAudio>,
    pub listener_motion: Option<&'a mut crate::ListenerMotion>,
}

impl<'a> CheckpointFrame<'a> {
    pub fn new(origin: &'a mut gana_core::WorldOrigin) -> Self {
        Self {
            origin,
            particles: None,
            audio: None,
            listener_motion: None,
        }
    }
}

#[derive(Clone)]
struct SessionCinematic {
    timeline: Arc<crate::CinematicTimeline>,
    player: crate::TimelinePlayer,
    events: Vec<crate::TimelineEvent>,
}

impl SessionCinematic {
    fn encode_checkpoint(
        &self,
        scene: Option<&Arc<crate::CinematicTimeline>>,
    ) -> Result<String, String> {
        use std::{collections::BTreeMap, fmt::Write};
        let timeline = self.timeline.encode()?;
        let player = self.player.encode_checkpoint();
        let indices: BTreeMap<_, _> = self
            .timeline
            .events()
            .iter()
            .enumerate()
            .map(|(i, event)| ((event.time.to_bits(), event.name.as_str()), i))
            .collect();
        let mut events = String::new();
        if self.events.len() > MAX_PENDING_TRIGGERS {
            return Err("Too many cinematic events".into());
        }
        for event in &self.events {
            let index = indices
                .get(&(event.time.to_bits(), event.name.as_str()))
                .ok_or("Unknown pending cinematic event")?;
            writeln!(&mut events, "{index}").map_err(|e| e.to_string())?;
        }
        let is_scene = scene.is_some_and(|s| Arc::ptr_eq(s, &self.timeline));
        let mut out = format!("gana-session-cinematic 1\nscene {}\n", u8::from(is_scene));
        for (label, data) in [
            ("timeline", timeline),
            ("player", player),
            ("events", events),
        ] {
            writeln!(&mut out, "{label} {}", data.len()).map_err(|e| e.to_string())?;
            out.push_str(&data);
        }
        Ok(out)
    }

    fn decode_checkpoint(
        text: &str,
        scene: Option<&Arc<crate::CinematicTimeline>>,
    ) -> Result<Self, String> {
        let rest = text
            .strip_prefix("gana-session-cinematic 1\n")
            .ok_or("Invalid cinematic checkpoint")?;
        let (source, mut rest) = rest.split_once('\n').ok_or("Missing cinematic source")?;
        let is_scene = match source {
            "scene 0" => false,
            "scene 1" => true,
            _ => return Err("Invalid cinematic source".into()),
        };
        let timeline = crate::save_game::session_section(&mut rest, "timeline")?;
        let timeline = if is_scene {
            let scene = scene.ok_or("Missing scene cinematic")?;
            if scene.encode()? != timeline {
                return Err("Scene cinematic differs".into());
            }
            scene.clone()
        } else {
            Arc::new(crate::CinematicTimeline::decode(timeline)?)
        };
        let player = crate::TimelinePlayer::decode_checkpoint(
            crate::save_game::session_section(&mut rest, "player")?,
            &timeline,
        )?;
        let event_data = crate::save_game::session_section(&mut rest, "events")?;
        if !rest.is_empty() {
            return Err("Unexpected cinematic checkpoint data".into());
        }
        let mut events = Vec::new();
        for line in event_data.lines() {
            if events.len() >= MAX_PENDING_TRIGGERS {
                return Err("Too many cinematic events".into());
            }
            let index: usize = line.parse().map_err(|_| "Invalid cinematic event index")?;
            events.push(
                timeline
                    .events()
                    .get(index)
                    .ok_or("Unknown cinematic event index")?
                    .clone(),
            );
        }
        Ok(Self {
            timeline,
            player,
            events,
        })
    }
}

/// A play session owns a scene snapshot and never changes the editor scene.
pub struct PlaySession {
    scene: Scene,
    clock: FixedClock,
    water_ticks: u64,
    water_waves: gana_core::WaterWaves,
    water_index: Option<gana_core::WaterSurfaceIndex>,
    input: InputMap,
    character: Character,
    previous: [f32; 3],
    paused: bool,
    alpha: f32,
    view_yaw: Option<f32>,
    view_pitch: f32,
    colliders: Option<CollisionWorld>,
    dynamics: Option<BoxDynamics>,
    streamed_bodies: Option<std::collections::BTreeMap<u64, crate::dynamics::StreamedBodyState>>,
    streamed_initial: std::collections::BTreeMap<u64, crate::dynamics::StreamedBodyState>,
    streamed_migrations: std::collections::BTreeMap<u64, gana_core::CellCoord>,
    streamed_origin: [f64; 3],
    streamed_camera: Option<gana_core::SceneCamera>,
    streamed_timeline: Option<Arc<crate::CinematicTimeline>>,
    streamed_timeline_text: Option<String>,
    body_objects: Vec<(usize, u64)>,
    kinematic_objects: HashSet<usize>,
    box_objects: HashSet<u64>,
    mesh_objects: HashSet<u64>,
    trigger_overlaps: HashSet<(u64, u64)>,
    trigger_events: Vec<TriggerEvent>,
    terrain: TerrainCollision,
    vegetation: Option<crate::SceneVegetation>,
    mesh_collision: crate::MeshCollision,
    graph: Option<(Program, GraphState)>,
    graph_definition: Option<String>,
    behaviors: Option<crate::SceneBehaviorRuntime>,
    ui: Option<crate::UiTree>,
    localization: Option<crate::LocalizationCatalog>,
    locale: Option<String>,
    ui_events: VecDeque<crate::UiEvent>,
    pending_ui_clicks: VecDeque<u64>,
    graph_signals: Vec<u32>,
    audio_interactions: Vec<u64>,
    scene_cinematic: Option<Arc<crate::CinematicTimeline>>,
    cinematic: Option<SessionCinematic>,
}

impl PlaySession {
    /// Read layers and play state without buffering the world-change document.
    pub fn read_layered_checkpoint_with_origin<T>(
        store: &crate::SaveStore,
        slot: &str,
        world_id: u128,
        recovery: crate::SaveRecovery,
        catalog: &gana_core::WorldCellCatalog,
        decode_layers: impl FnOnce(&mut dyn std::io::BufRead) -> Result<T, String>,
        migrate: impl FnMut(u32, &[u8]) -> Result<Vec<u8>, String>,
    ) -> Result<(PreparedOriginCheckpoint, Option<T>), String> {
        use crate::save_game::{checkpoint_line, checkpoint_section};
        store.read_verified(
            slot,
            recovery,
            |reader, info| {
                let first = checkpoint_line(reader)?;
                let (origin, play, layers) = if first == "gana-layered-play 1\n" {
                    let layers = checkpoint_section(reader, "layers", decode_layers)?;
                    let (origin, play) = checkpoint_section(reader, "play", |section| {
                        read_origin_checkpoint(section, world_id, catalog)
                    })?;
                    if !reader.fill_buf().map_err(|e| e.to_string())?.is_empty() {
                        return Err("Unexpected layered checkpoint data".into());
                    }
                    (origin, play, Some(layers))
                } else {
                    let mut chained = std::io::BufReader::new(first.as_bytes().chain(reader));
                    let (origin, play) = read_origin_checkpoint(&mut chained, world_id, catalog)?;
                    (origin, play, None)
                };
                Ok((PreparedOriginCheckpoint { info, origin, play }, layers))
            },
            migrate,
        )
    }

    /// Install a prepared checkpoint while coordinating live spatial effects.
    #[allow(clippy::too_many_arguments)]
    pub fn restore_prepared_streamed_checkpoint_with_origin(
        &mut self,
        prepared: PreparedOriginCheckpoint,
        catalog: &gana_core::WorldCellCatalog,
        frame: CheckpointFrame<'_>,
        install: impl FnOnce(&crate::WorldChanges, [f64; 3]) -> Result<(), String>,
    ) -> Result<crate::LoadedGameSession, String> {
        if self.streamed_bodies.is_none() {
            return Err("Checkpoint requires a streamed session".into());
        }
        self.restore_origin_decoded(
            prepared.info,
            prepared.origin,
            prepared.play,
            catalog,
            frame,
            install,
            false,
        )
    }

    /// Install a prepared checkpoint in a headless streamed host.
    pub fn restore_prepared_headless_checkpoint_with_origin(
        &mut self,
        prepared: PreparedOriginCheckpoint,
        catalog: &gana_core::WorldCellCatalog,
        origin: &mut gana_core::WorldOrigin,
        install: impl FnOnce(&crate::WorldChanges, [f64; 3]) -> Result<(), String>,
    ) -> Result<crate::LoadedGameSession, String> {
        if self.streamed_bodies.is_none() {
            return Err("Checkpoint requires a streamed session".into());
        }
        self.restore_origin_decoded(
            prepared.info,
            prepared.origin,
            prepared.play,
            catalog,
            CheckpointFrame::new(origin),
            install,
            true,
        )
    }
    /// Rebase a streamed session after the host has arranged to localize every
    /// subsequent world snapshot with the resulting origin. Cell IDs stay global.
    /// Hold the audio device lock while coordinating external effects.
    pub fn rebase_streamed_origin_with_effects(
        &mut self,
        origin: &mut gana_core::WorldOrigin,
        observer: [f64; 3],
        particles: Option<&mut crate::SceneParticles>,
        audio: Option<&mut crate::SceneAudio>,
        listener_motion: Option<&mut crate::ListenerMotion>,
    ) -> Result<Option<[f32; 3]>, String> {
        self.rebase_streamed_origin_inner(
            origin,
            observer,
            particles,
            audio,
            listener_motion,
            false,
        )
    }

    /// Rebase a headless host that owns no external audio or particle state.
    pub fn rebase_streamed_origin_headless(
        &mut self,
        origin: &mut gana_core::WorldOrigin,
        observer: [f64; 3],
    ) -> Result<Option<[f32; 3]>, String> {
        self.rebase_streamed_origin_inner(origin, observer, None, None, None, true)
    }

    fn rebase_streamed_origin_inner(
        &mut self,
        origin: &mut gana_core::WorldOrigin,
        observer: [f64; 3],
        particles: Option<&mut crate::SceneParticles>,
        audio: Option<&mut crate::SceneAudio>,
        listener_motion: Option<&mut crate::ListenerMotion>,
        headless: bool,
    ) -> Result<Option<[f32; 3]>, String> {
        if self.streamed_bodies.is_none() || self.streamed_origin != origin.position() {
            return Err("Origin does not match the streamed session".into());
        }
        let mut next = *origin;
        let Some(delta) = next.rebase_exact(observer)? else {
            return Ok(None);
        };
        if let Some(p) = particles.as_deref() {
            p.validate_origin_shift(delta)?;
        }
        if let Some(a) = audio.as_deref() {
            a.validate_origin_shift(delta)?;
        }
        if let Some(m) = listener_motion.as_deref() {
            m.validate_origin_shift(delta)?;
        }
        self.shift_local_frame_inner(
            delta,
            particles.is_some() || headless,
            audio.is_some() || headless,
            Some(next.position()),
        )?;
        if let Some(p) = particles {
            p.shift_origin(delta)?;
        }
        if let Some(a) = audio {
            a.shift_origin(delta)?;
        }
        if let Some(m) = listener_motion {
            m.shift_origin(delta)?;
        }
        *origin = next;
        Ok(Some(delta))
    }

    /// Save the session together with its current world-origin frame.
    pub fn save_game_checkpoint_with_origin(
        &self,
        store: &crate::SaveStore,
        slot: &str,
        world_id: u128,
        changes: &crate::WorldChanges,
        catalog: &gana_core::WorldCellCatalog,
        origin: gana_core::WorldOrigin,
    ) -> Result<(), String> {
        let (header, play) = self.prepare_origin_checkpoint(world_id, changes, catalog, origin)?;
        store.save_with_writer(slot, |writer| {
            writer.write_all(header.as_bytes())?;
            play.write_to(writer)
        })
    }

    /// Encode an origin-aware checkpoint for a host-managed save envelope.
    pub fn encode_origin_game_checkpoint(
        &self,
        world_id: u128,
        changes: &crate::WorldChanges,
        catalog: &gana_core::WorldCellCatalog,
        origin: gana_core::WorldOrigin,
    ) -> Result<String, String> {
        let (header, play) = self.prepare_origin_checkpoint(world_id, changes, catalog, origin)?;
        let mut bytes = header.into_bytes();
        play.write_to(&mut bytes).map_err(|e| e.to_string())?;
        String::from_utf8(bytes).map_err(|e| e.to_string())
    }

    fn prepare_origin_checkpoint<'a>(
        &'a self,
        world_id: u128,
        changes: &'a crate::WorldChanges,
        catalog: &gana_core::WorldCellCatalog,
        origin: gana_core::WorldOrigin,
    ) -> Result<(String, PlayCheckpoint<'a>), String> {
        if self.streamed_bodies.is_some() && origin.position() != self.streamed_origin {
            return Err("Checkpoint origin does not match the streamed session".into());
        }
        let origin = origin.encode_checkpoint();
        gana_core::WorldOrigin::decode_checkpoint(&origin)?;
        let play = self.prepare_game_checkpoint(world_id, changes, catalog)?;
        let header = format!(
            "gana-origin-play 1\norigin {}\n{}play {}\n",
            origin.len(),
            origin,
            play.len()
        );
        Ok((header, play))
    }

    /// Save a layered, origin-aware checkpoint without materializing the play payload.
    #[allow(clippy::too_many_arguments)]
    pub fn save_layered_game_checkpoint_with_origin(
        &self,
        store: &crate::SaveStore,
        slot: &str,
        world_id: u128,
        changes: &crate::WorldChanges,
        catalog: &gana_core::WorldCellCatalog,
        origin: gana_core::WorldOrigin,
        layers: &crate::WorldChangeLayers,
    ) -> Result<(), String> {
        if layers.resolved() != changes {
            return Err("World layers do not match the live checkpoint overrides".into());
        }
        let (header, play) = self.prepare_origin_checkpoint(world_id, changes, catalog, origin)?;
        let length = header.len() as u64 + play.len();
        store.save_layered_checkpoint_with(slot, layers, length, |writer| {
            writer.write_all(header.as_bytes())?;
            play.write_to(writer)
        })
    }

    /// Restore at a frame boundary, coordinating caller-owned spatial effects.
    /// The supplied origin must describe the current session. Hold any audio
    /// device lock throughout the call. Returned overlays still need applying.
    #[allow(clippy::too_many_arguments)]
    pub fn load_game_checkpoint_with_origin(
        &mut self,
        store: &crate::SaveStore,
        slot: &str,
        world_id: u128,
        recovery: crate::SaveRecovery,
        catalog: &gana_core::WorldCellCatalog,
        frame: CheckpointFrame<'_>,
        migrate: impl FnMut(u32, &[u8]) -> Result<Vec<u8>, String>,
    ) -> Result<crate::LoadedGameSession, String> {
        let (info, origin, play) =
            read_origin_slot(store, slot, recovery, world_id, catalog, migrate)?;
        self.restore_origin_decoded(info, origin, play, catalog, frame, |_, _| Ok(()), false)
    }

    /// Restore a headless session after the host installs the validated world
    /// overlay. A rejected overlay leaves the session and origin unchanged.
    #[allow(clippy::too_many_arguments)]
    pub fn load_headless_game_checkpoint_with_origin(
        &mut self,
        store: &crate::SaveStore,
        slot: &str,
        world_id: u128,
        recovery: crate::SaveRecovery,
        catalog: &gana_core::WorldCellCatalog,
        origin: &mut gana_core::WorldOrigin,
        migrate: impl FnMut(u32, &[u8]) -> Result<Vec<u8>, String>,
        install: impl FnOnce(&crate::WorldChanges) -> Result<(), String>,
    ) -> Result<crate::LoadedGameSession, String> {
        let (info, target, play) =
            read_origin_slot(store, slot, recovery, world_id, catalog, migrate)?;
        self.restore_origin_decoded(
            info,
            target,
            play,
            catalog,
            CheckpointFrame::new(origin),
            |changes, _| install(changes),
            true,
        )
    }

    /// Restore a streamed checkpoint and its world overlay at a frame boundary.
    /// The host must hold its audio lock while supplying audio state in the frame.
    #[allow(clippy::too_many_arguments)]
    pub fn load_streamed_game_checkpoint_with_origin(
        &mut self,
        store: &crate::SaveStore,
        slot: &str,
        world_id: u128,
        recovery: crate::SaveRecovery,
        catalog: &gana_core::WorldCellCatalog,
        frame: CheckpointFrame<'_>,
        migrate: impl FnMut(u32, &[u8]) -> Result<Vec<u8>, String>,
        install: impl FnOnce(&crate::WorldChanges, [f64; 3]) -> Result<(), String>,
    ) -> Result<crate::LoadedGameSession, String> {
        if self.streamed_bodies.is_none() {
            return Err("Checkpoint requires a streamed session".into());
        }
        let (info, origin, play) =
            read_origin_slot(store, slot, recovery, world_id, catalog, migrate)?;
        self.restore_origin_decoded(info, origin, play, catalog, frame, install, false)
    }

    /// Restore an already loaded checkpoint after a host has unpacked its envelope.
    #[allow(clippy::too_many_arguments)]
    pub fn restore_streamed_checkpoint_with_origin(
        &mut self,
        loaded: crate::LoadedSave,
        world_id: u128,
        catalog: &gana_core::WorldCellCatalog,
        frame: CheckpointFrame<'_>,
        install: impl FnOnce(&crate::WorldChanges, [f64; 3]) -> Result<(), String>,
    ) -> Result<crate::LoadedGameSession, String> {
        if self.streamed_bodies.is_none() {
            return Err("Checkpoint requires a streamed session".into());
        }
        self.load_origin_checkpoint_inner(loaded, world_id, catalog, frame, install, false)
    }

    /// Restore an unpacked checkpoint in a headless streamed host.
    pub fn restore_headless_checkpoint_with_origin(
        &mut self,
        loaded: crate::LoadedSave,
        world_id: u128,
        catalog: &gana_core::WorldCellCatalog,
        origin: &mut gana_core::WorldOrigin,
        install: impl FnOnce(&crate::WorldChanges, [f64; 3]) -> Result<(), String>,
    ) -> Result<crate::LoadedGameSession, String> {
        if self.streamed_bodies.is_none() {
            return Err("Checkpoint requires a streamed session".into());
        }
        self.load_origin_checkpoint_inner(
            loaded,
            world_id,
            catalog,
            CheckpointFrame::new(origin),
            install,
            true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn load_origin_checkpoint_inner(
        &mut self,
        loaded: crate::LoadedSave,
        world_id: u128,
        catalog: &gana_core::WorldCellCatalog,
        frame: CheckpointFrame<'_>,
        install: impl FnOnce(&crate::WorldChanges, [f64; 3]) -> Result<(), String>,
        headless: bool,
    ) -> Result<crate::LoadedGameSession, String> {
        let (target, play) =
            read_origin_checkpoint(&mut loaded.data.as_slice(), world_id, catalog)?;
        let info = crate::save_game::SaveInfo {
            source: loaded.source,
            original_version: loaded.original_version,
            version: loaded.version,
        };
        self.restore_origin_decoded(info, target, play, catalog, frame, install, headless)
    }

    #[allow(clippy::too_many_arguments)]
    fn restore_origin_decoded(
        &mut self,
        info: crate::save_game::SaveInfo,
        target: gana_core::WorldOrigin,
        play: DecodedPlay,
        catalog: &gana_core::WorldCellCatalog,
        frame: CheckpointFrame<'_>,
        install: impl FnOnce(&crate::WorldChanges, [f64; 3]) -> Result<(), String>,
        headless: bool,
    ) -> Result<crate::LoadedGameSession, String> {
        play.changes.validate_catalog(catalog)?;
        let delta = frame.origin.delta_to(target)?;
        if self.streamed_bodies.is_some() && frame.origin.position() != self.streamed_origin {
            return Err("Checkpoint origin does not match the streamed session".into());
        }
        let shifted = delta.iter().any(|&v| v != 0.);
        if shifted {
            if let Some(p) = frame.particles.as_deref() {
                p.validate_origin_shift(delta)?;
            }
            if let Some(a) = frame.audio.as_deref() {
                a.validate_origin_shift(delta)?;
            }
            if let Some(m) = frame.listener_motion.as_deref() {
                m.validate_origin_shift(delta)?;
            }
        }
        let vegetation_frame = if shifted {
            self.vegetation
                .as_ref()
                .map(|v| v.shifted_frame(delta))
                .transpose()?
        } else {
            None
        };
        let mut candidate = self.checkpoint_candidate();
        if shifted {
            candidate.shift_local_frame_inner(
                delta,
                frame.particles.is_some() || headless,
                frame.audio.is_some() || headless,
                self.streamed_bodies.as_ref().map(|_| target.position()),
            )?;
        }
        let result = candidate.restore_decoded_play(info, play, catalog)?;
        let world_position = target.to_world(candidate.character.position)?;
        install(&result.changes, world_position)?;
        if shifted {
            if let Some(p) = frame.particles {
                p.shift_origin(delta)?;
            }
            if let Some(a) = frame.audio {
                a.shift_origin(delta)?;
            }
            if let Some(m) = frame.listener_motion {
                m.shift_origin(delta)?;
            }
        }
        candidate.vegetation = self.vegetation.take();
        if let (Some(v), Some(origin)) = (&mut candidate.vegetation, vegetation_frame) {
            v.set_frame(origin);
        }
        *self = candidate;
        *frame.origin = target;
        Ok(result)
    }

    fn checkpoint_candidate(&self) -> Self {
        Self {
            scene: self.scene.clone(),
            clock: self.clock.clone(),
            water_ticks: self.water_ticks,
            water_waves: self.water_waves.clone(),
            water_index: self.water_index.clone(),
            input: self.input.clone(),
            character: self.character.clone(),
            previous: self.previous,
            paused: self.paused,
            alpha: self.alpha,
            view_yaw: self.view_yaw,
            view_pitch: self.view_pitch,
            colliders: self.colliders.clone(),
            dynamics: self.dynamics.clone(),
            streamed_bodies: self.streamed_bodies.clone(),
            streamed_initial: self.streamed_initial.clone(),
            streamed_migrations: self.streamed_migrations.clone(),
            streamed_origin: self.streamed_origin,
            streamed_camera: self.streamed_camera,
            streamed_timeline: self.streamed_timeline.clone(),
            streamed_timeline_text: self.streamed_timeline_text.clone(),
            body_objects: self.body_objects.clone(),
            kinematic_objects: self.kinematic_objects.clone(),
            box_objects: self.box_objects.clone(),
            mesh_objects: self.mesh_objects.clone(),
            trigger_overlaps: self.trigger_overlaps.clone(),
            trigger_events: self.trigger_events.clone(),
            terrain: self.terrain.clone(),
            vegetation: None,
            mesh_collision: self.mesh_collision.clone(),
            graph: self.graph.clone(),
            graph_definition: self.graph_definition.clone(),
            behaviors: self.behaviors.clone(),
            ui: self.ui.clone(),
            localization: self.localization.clone(),
            locale: self.locale.clone(),
            ui_events: self.ui_events.clone(),
            pending_ui_clicks: self.pending_ui_clicks.clone(),
            graph_signals: self.graph_signals.clone(),
            audio_interactions: self.audio_interactions.clone(),
            scene_cinematic: self.scene_cinematic.clone(),
            cinematic: self.cinematic.clone(),
        }
    }

    /// Save player, graph, behavior and world-overlay state in one slot.
    /// Includes dynamic boxes and active cinematic playback.
    pub fn save_game_checkpoint(
        &self,
        store: &crate::SaveStore,
        slot: &str,
        world_id: u128,
        changes: &crate::WorldChanges,
        catalog: &gana_core::WorldCellCatalog,
    ) -> Result<(), String> {
        if self.streamed_origin != [0.; 3] {
            return Err("Use an origin checkpoint for a rebased streamed session".into());
        }
        let payload = self.prepare_game_checkpoint(world_id, changes, catalog)?;
        store.save_with_writer(slot, |writer| payload.write_to(writer))
    }

    #[cfg(test)]
    fn encode_game_checkpoint(
        &self,
        world_id: u128,
        changes: &crate::WorldChanges,
        catalog: &gana_core::WorldCellCatalog,
    ) -> Result<String, String> {
        let payload = self.prepare_game_checkpoint(world_id, changes, catalog)?;
        let mut bytes = Vec::new();
        payload.write_to(&mut bytes).map_err(|e| e.to_string())?;
        String::from_utf8(bytes).map_err(|e| e.to_string())
    }

    fn prepare_game_checkpoint<'a>(
        &'a self,
        world_id: u128,
        changes: &'a crate::WorldChanges,
        catalog: &gana_core::WorldCellCatalog,
    ) -> Result<PlayCheckpoint<'a>, String> {
        let streamed_physics = if let Some(archive) = &self.streamed_bodies {
            let mut solver = self.dynamics.clone().unwrap_or_default();
            if self.dynamics.is_none() {
                solver.set_continuous_pairs(self.scene.continuous_box_collisions);
            }
            solver.validate_stream_constraints(&self.scene)?;
            let mut states = archive.clone();
            for body in solver.bodies() {
                if states
                    .insert(
                        body.id,
                        solver
                            .streamed_state(body.id)
                            .ok_or("Missing streamed body")?,
                    )
                    .is_some()
                {
                    return Err("Duplicate streamed body state".into());
                }
            }
            Some(solver.encode_streamed_checkpoint(&states)?)
        } else {
            None
        };
        let mut migrations = self.streamed_migrations.clone();
        if self.streamed_bodies.is_some() {
            // A save can occur after a physics tick and before the host's next
            // streaming synchronization. Capture crossings in that interval.
            let partition = gana_core::WorldPartition::new(catalog.cell_size())?;
            for (&id, initial) in &self.streamed_initial {
                let body = self
                    .dynamics
                    .as_ref()
                    .and_then(|d| d.body(id))
                    .ok_or("Missing resident streamed body")?;
                let cell = |p: [f32; 3]| self.streamed_cell_at(&partition, p);
                let source = cell(initial.body.position)?;
                if cell(body.position)? != source && !migrations.contains_key(&id) {
                    if catalog.coverage(source).is_none() {
                        return Err("Unknown streamed body source".into());
                    }
                    migrations.insert(id, source);
                }
            }
        }
        self.scene.lighting.validate()?;
        if !self.character.position.iter().all(|v| v.is_finite())
            || !self.character.vertical_velocity.is_finite()
            || self.view_yaw.is_some_and(|v| !v.is_finite())
            || !self.view_pitch.is_finite()
            || self.view_pitch.abs() > std::f32::consts::FRAC_PI_2
        {
            return Err("Invalid player state".into());
        }
        let game = crate::save_game::GamePayload::new(
            world_id,
            changes,
            catalog,
            self.behaviors.as_ref(),
        )?;
        let graph = self
            .graph
            .as_ref()
            .map(|(_, state)| state.encode_runtime_state())
            .transpose()?
            .unwrap_or_default();
        let dynamics = if streamed_physics.is_some() {
            String::new()
        } else {
            self.dynamics
                .as_ref()
                .map(BoxDynamics::encode_checkpoint)
                .unwrap_or_default()
        };
        let cinematic = self
            .cinematic
            .as_ref()
            .map(|c| c.encode_checkpoint(self.scene_cinematic.as_ref()))
            .transpose()?
            .unwrap_or_default();
        let [x, y, z] = self.character.position;
        let yaw = self
            .view_yaw
            .map_or_else(|| "-".into(), |v| format!("{:08x}", v.to_bits()));
        let version = if !migrations.is_empty() {
            4
        } else if streamed_physics.is_some() {
            3
        } else {
            2
        };
        let header = format!(
            "gana-play-checkpoint {version}\nplayer {:08x} {:08x} {:08x} {:08x} {} {} {:08x} {:08x} {} {}\n",
            x.to_bits(), y.to_bits(), z.to_bits(), self.character.vertical_velocity.to_bits(),
            u8::from(self.character.grounded), yaw, self.view_pitch.to_bits(),
            self.scene.lighting.intensity.to_bits(), self.clock.tick(), self.water_ticks
        );
        let mut sections = vec![
            (
                "graph-definition",
                Cow::Borrowed(self.graph_definition.as_deref().unwrap_or("")),
            ),
            ("graph-state", Cow::Owned(graph)),
            (
                "locale",
                Cow::Borrowed(self.locale.as_deref().unwrap_or("")),
            ),
            ("dynamics", Cow::Owned(dynamics)),
            ("cinematic", Cow::Owned(cinematic)),
        ];
        if let Some(physics) = streamed_physics {
            sections.push(("streamed-physics", Cow::Owned(physics)));
        }
        if version == 4 {
            use std::fmt::Write as _;
            let mut owners = String::from("gana-streamed-migrations 1\n");
            for (id, source) in migrations {
                if catalog.coverage(source).is_none() {
                    return Err("Unknown streamed body source".into());
                }
                writeln!(&mut owners, "{} {} {}", id, source.x, source.z)
                    .map_err(|e| e.to_string())?;
            }
            sections.push(("streamed-migrations", Cow::Owned(owners)));
        }
        Ok(PlayCheckpoint {
            header,
            game,
            sections,
        })
    }

    /// Restore supported state at a frame boundary. Returned world changes
    /// must be applied to their cells by the caller.
    pub fn load_game_checkpoint(
        &mut self,
        store: &crate::SaveStore,
        slot: &str,
        world_id: u128,
        recovery: crate::SaveRecovery,
        catalog: &gana_core::WorldCellCatalog,
        migrate: impl FnMut(u32, &[u8]) -> Result<Vec<u8>, String>,
    ) -> Result<crate::LoadedGameSession, String> {
        if self.streamed_origin != [0.; 3] {
            return Err("Use an origin checkpoint for a rebased streamed session".into());
        }
        let (info, decoded) = store.read_verified(
            slot,
            recovery,
            |reader, info| Ok((info, read_play_checkpoint(reader, world_id, catalog)?)),
            migrate,
        )?;
        self.restore_decoded_play(info, decoded, catalog)
    }

    #[cfg(test)]
    fn restore_game_checkpoint(
        &mut self,
        loaded: crate::LoadedSave,
        world_id: u128,
        catalog: &gana_core::WorldCellCatalog,
    ) -> Result<crate::LoadedGameSession, String> {
        self.restore_game_checkpoint_data(&loaded, &loaded.data, world_id, catalog)
    }

    #[cfg(test)]
    fn restore_game_checkpoint_data(
        &mut self,
        loaded: &crate::LoadedSave,
        data: &[u8],
        world_id: u128,
        catalog: &gana_core::WorldCellCatalog,
    ) -> Result<crate::LoadedGameSession, String> {
        let decoded = read_play_checkpoint(&mut &data[..], world_id, catalog)?;
        self.restore_decoded_play(
            crate::save_game::SaveInfo {
                source: loaded.source,
                original_version: loaded.original_version,
                version: loaded.version,
            },
            decoded,
            catalog,
        )
    }

    fn restore_decoded_play(
        &mut self,
        loaded: crate::save_game::SaveInfo,
        decoded: DecodedPlay,
        catalog: &gana_core::WorldCellCatalog,
    ) -> Result<crate::LoadedGameSession, String> {
        let DecodedPlay {
            prefix: text,
            sections,
            changes,
            behavior: checkpoint,
        } = decoded;
        let text = text.as_str();
        let (body, version) = if let Some(body) = text.strip_prefix("gana-play-checkpoint 4\n") {
            if self.streamed_bodies.is_none() {
                return Err("Streamed checkpoint requires a streamed session".into());
            }
            (body, 4)
        } else if let Some(body) = text.strip_prefix("gana-play-checkpoint 3\n") {
            if self.streamed_bodies.is_none() {
                return Err("Streamed checkpoint requires a streamed session".into());
            }
            (body, 3)
        } else if let Some(body) = text.strip_prefix("gana-play-checkpoint 2\n") {
            (body, 2)
        } else {
            (
                text.strip_prefix("gana-play-checkpoint 1\n")
                    .ok_or("Invalid play checkpoint")?,
                1,
            )
        };
        let (player, _) = body
            .split_once('\n')
            .ok_or("Incomplete player checkpoint")?;
        let mut rest = sections.as_str();
        let fields: Vec<_> = player.split_whitespace().collect();
        let ["player", x, y, z, velocity, grounded, yaw, pitch, sun, tick, water] =
            fields.as_slice()
        else {
            return Err("Invalid player checkpoint".into());
        };
        fn float(bits: &str) -> Result<f32, String> {
            if bits.len() != 8 || !bits.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("Invalid checkpoint number".into());
            }
            let value = f32::from_bits(
                u32::from_str_radix(bits, 16).map_err(|_| "Invalid checkpoint number")?,
            );
            if !value.is_finite() {
                return Err("Invalid checkpoint number".into());
            }
            Ok(value)
        }
        let position = [float(x)?, float(y)?, float(z)?];
        let velocity = float(velocity)?;
        let grounded = match *grounded {
            "0" => false,
            "1" => true,
            _ => return Err("Invalid grounded state".into()),
        };
        let yaw = if *yaw == "-" { None } else { Some(float(yaw)?) };
        let pitch = float(pitch)?;
        if pitch.abs() > std::f32::consts::FRAC_PI_2 {
            return Err("Invalid view pitch".into());
        }
        let sun = float(sun)?;
        let mut lighting = self.scene.lighting;
        lighting.intensity = sun;
        lighting.validate()?;
        let tick = tick.parse::<u64>().map_err(|_| "Invalid clock tick")?;
        let water = water.parse::<u64>().map_err(|_| "Invalid water tick")?;
        let definition = crate::save_game::session_section(&mut rest, "graph-definition")?;
        let graph = crate::save_game::session_section(&mut rest, "graph-state")?;
        let locale = crate::save_game::session_section(&mut rest, "locale")?;
        let (dynamics, cinematic) = if version >= 2 {
            let dynamics = crate::save_game::session_section(&mut rest, "dynamics")?;
            let cinematic = crate::save_game::session_section(&mut rest, "cinematic")?;
            (dynamics, cinematic)
        } else {
            ("", "")
        };
        let streamed = if version >= 3 {
            Some(crate::save_game::session_section(
                &mut rest,
                "streamed-physics",
            )?)
        } else {
            None
        };
        let mut migrations = std::collections::BTreeMap::new();
        if version == 4 {
            let owners = crate::save_game::session_section(&mut rest, "streamed-migrations")?;
            if owners.len() > 256 * 1024 {
                return Err("Too many streamed body migrations".into());
            }
            let mut lines = owners.lines();
            if lines.next() != Some("gana-streamed-migrations 1") {
                return Err("Invalid streamed body migrations".into());
            }
            for line in lines {
                let fields: Vec<_> = line.split_whitespace().collect();
                let [id, x, z] = fields.as_slice() else {
                    return Err("Invalid streamed body migration".into());
                };
                let id = id.parse::<u64>().map_err(|_| "Invalid streamed body ID")?;
                let source = gana_core::CellCoord {
                    x: x.parse().map_err(|_| "Invalid streamed source")?,
                    z: z.parse().map_err(|_| "Invalid streamed source")?,
                };
                if id == 0
                    || catalog.coverage(source).is_none()
                    || migrations.len() >= crate::dynamics::MAX_STREAMED_BODIES
                    || migrations.insert(id, source).is_some()
                {
                    return Err("Invalid or duplicate streamed body migration".into());
                }
            }
        }
        if version < 3 && self.streamed_bodies.is_some() {
            return Err("Legacy checkpoints lack streamed physics state".into());
        }
        if !rest.is_empty() || definition != self.graph_definition.as_deref().unwrap_or("") {
            return Err("Play checkpoint graph configuration differs".into());
        }
        let graph_state = match &self.graph {
            Some(_) => Some(GraphState::decode_runtime_state(
                graph,
                &Graph::decode(definition)?,
            )?),
            None if graph.is_empty() => None,
            None => return Err("Unexpected graph state".into()),
        };
        let mut restored_archive = None;
        let dynamics = if let Some(physics) = streamed {
            if !dynamics.is_empty() {
                return Err("Unexpected streamed dynamics section".into());
            }
            if let Some(current) = &self.dynamics {
                current.validate_stream_constraints(&self.scene)?;
            }
            let (settings, mut states) = BoxDynamics::decode_streamed_checkpoint(physics)?;
            if migrations.keys().any(|id| !states.contains_key(id)) {
                return Err("Migrating body is missing from checkpoint".into());
            }
            let mut next = self.dynamics.clone().unwrap_or_default();
            next.copy_stream_settings(&settings);
            let ids: Vec<_> = next.bodies().map(|body| body.id).collect();
            for id in &ids {
                let state = states
                    .remove(id)
                    .or_else(|| self.streamed_initial.get(id).copied())
                    .ok_or("Missing authored streamed body state")?;
                next.restore_streamed_state(state)?;
            }
            if states.len() + ids.len() > crate::dynamics::MAX_STREAMED_BODIES {
                return Err("Streamed physics body budget exceeded".into());
            }
            restored_archive = Some(states);
            Some(next)
        } else {
            match (&self.dynamics, dynamics.is_empty()) {
                (Some(current), false) => Some(current.decode_checkpoint(dynamics)?),
                (None, true) => None,
                _ => return Err("Play checkpoint dynamic body configuration differs".into()),
            }
        };
        let mut restored_scene = None;
        if let Some(bodies) = &dynamics {
            let mut scene = self.scene.clone();
            let transforms = scene.world_transforms()?;
            let indices: std::collections::HashMap<_, _> = scene
                .objects
                .iter()
                .enumerate()
                .map(|(index, object)| (object.id, index))
                .collect();
            let anchors: HashSet<_> = scene
                .box_colliders
                .iter()
                .filter(|c| c.body.is_none() && !c.trigger)
                .map(|c| c.object)
                .collect();
            for (id, position) in bodies.distance_anchors() {
                let index = *indices.get(&id).ok_or("Missing distance anchor")?;
                if !self.box_objects.contains(&id)
                    || !anchors.contains(&id)
                    || transforms[index].translation != position
                {
                    return Err("Distance anchor differs from scene".into());
                }
            }
            for &(index, id) in &self.body_objects {
                if scene.objects.get(index).is_none_or(|o| o.id != id) {
                    return Err("Dynamic body scene mapping differs".into());
                }
                scene.objects[index].transform.position =
                    bodies.body(id).ok_or("Missing dynamic body")?.position;
            }
            scene.world_transforms()?;
            restored_scene = Some(scene);
        }
        let cinematic = if cinematic.is_empty() {
            None
        } else {
            Some(SessionCinematic::decode_checkpoint(
                cinematic,
                self.scene_cinematic.as_ref(),
            )?)
        };
        let locale = if locale.is_empty() {
            None
        } else {
            if !self
                .localization
                .as_ref()
                .is_some_and(|catalog| catalog.locales().contains(&locale))
            {
                return Err("Unknown checkpoint locale".into());
            }
            Some(locale.to_owned())
        };
        let mut ui = self
            .scene
            .visual_ui
            .as_deref()
            .map(crate::UiDocument::decode)
            .transpose()?
            .map(|doc| doc.tree())
            .transpose()?;
        if let (Some(ui), Some(catalog), Some(locale)) = (&mut ui, &self.localization, &locale) {
            ui.localize(catalog, locale)?;
        }
        let mut behaviors = self.behaviors.clone();
        match (&mut behaviors, checkpoint.as_deref()) {
            (Some(runtime), Some(checkpoint)) => runtime.restore_checkpoint(checkpoint)?,
            (None, None) => {}
            _ => return Err("Play checkpoint behavior configuration differs".into()),
        }
        // Commit only after every section has been validated.
        self.character.position = position;
        self.character.vertical_velocity = velocity;
        self.character.grounded = grounded;
        self.previous = position;
        self.alpha = 1.;
        self.view_yaw = yaw;
        self.view_pitch = pitch;
        self.clock.restore_tick(tick);
        self.water_ticks = water;
        if let Some(scene) = restored_scene {
            self.scene = scene;
        }
        self.scene.lighting = lighting;
        self.dynamics = dynamics;
        if let Some(archive) = restored_archive {
            self.streamed_bodies = Some(archive);
            self.streamed_migrations = migrations;
        }
        self.cinematic = cinematic;
        self.behaviors = behaviors;
        if let (Some((_, state)), Some(next)) = (&mut self.graph, graph_state) {
            *state = next;
        }
        self.locale = locale;
        self.ui = ui;
        self.apply_ui_visibility();
        self.input.clear();
        self.trigger_overlaps.clear();
        self.trigger_events.clear();
        self.ui_events.clear();
        self.pending_ui_clicks.clear();
        self.graph_signals.clear();
        self.audio_interactions.clear();
        Ok(crate::LoadedGameSession {
            source: loaded.source,
            original_version: loaded.original_version,
            version: loaded.version,
            changes,
        })
    }
}

impl PlaySession {
    /// Rebase when the simulated character crosses the origin's threshold.
    /// Call after a simulation step and before producing local-space render or
    /// streaming inputs. The supplied origin must describe this session's frame.
    pub fn rebase_at_character(
        &mut self,
        origin: &mut gana_core::WorldOrigin,
    ) -> Result<Option<[f32; 3]>, String> {
        let observer = origin.to_world(self.character.position)?;
        self.rebase_origin(origin, observer)
    }

    /// Character-tracked rebasing with caller-owned spatial effects.
    /// The same coordination requirements as `rebase_origin_with_effects` apply.
    pub fn rebase_at_character_with_effects(
        &mut self,
        origin: &mut gana_core::WorldOrigin,
        particles: Option<&mut crate::SceneParticles>,
        audio: Option<&mut crate::SceneAudio>,
        listener_motion: Option<&mut crate::ListenerMotion>,
    ) -> Result<Option<[f32; 3]>, String> {
        let observer = origin.to_world(self.character.position)?;
        self.rebase_origin_with_effects(origin, observer, particles, audio, listener_motion)
    }

    /// Rebase a supported play snapshot and its interpolation history together.
    /// Particles and audio need
    /// their own frame handling and are rejected without changing the session.
    /// The caller supplies the session's current frame and a world-space observer.
    /// Rebasing is never automatic.
    pub fn rebase_origin(
        &mut self,
        origin: &mut gana_core::WorldOrigin,
        observer: [f64; 3],
    ) -> Result<Option<[f32; 3]>, String> {
        self.rebase_origin_inner(origin, observer, false, false)
    }

    /// Rebase with the caller-owned audio, particle and listener histories.
    /// Supply instances built from this session's scene and shift future external
    /// samples into the resulting frame. Hold any audio-device lock during the call.
    pub fn rebase_origin_with_effects(
        &mut self,
        origin: &mut gana_core::WorldOrigin,
        observer: [f64; 3],
        particles: Option<&mut crate::SceneParticles>,
        audio: Option<&mut crate::SceneAudio>,
        listener_motion: Option<&mut crate::ListenerMotion>,
    ) -> Result<Option<[f32; 3]>, String> {
        let mut next_origin = *origin;
        let Some(delta) = next_origin.rebase_exact(observer)? else {
            return Ok(None);
        };
        if let Some(particles) = particles.as_deref() {
            particles.validate_origin_shift(delta)?;
        }
        if let Some(audio) = audio.as_deref() {
            audio.validate_origin_shift(delta)?;
        }
        if let Some(motion) = listener_motion.as_deref() {
            motion.validate_origin_shift(delta)?;
        }
        let shifted =
            self.rebase_origin_inner(origin, observer, particles.is_some(), audio.is_some())?;
        if let Some(particles) = particles {
            particles.shift_origin(delta)?;
        }
        if let Some(audio) = audio {
            audio.shift_origin(delta)?;
        }
        if let Some(motion) = listener_motion {
            motion.shift_origin(delta)?;
        }
        Ok(shifted)
    }

    fn rebase_origin_inner(
        &mut self,
        origin: &mut gana_core::WorldOrigin,
        observer: [f64; 3],
        particles_coordinated: bool,
        audio_coordinated: bool,
    ) -> Result<Option<[f32; 3]>, String> {
        let mut next_origin = *origin;
        let Some(delta) = next_origin.rebase_exact(observer)? else {
            return Ok(None);
        };
        self.shift_local_frame(delta, particles_coordinated, audio_coordinated)?;
        *origin = next_origin;
        Ok(Some(delta))
    }

    fn shift_local_frame(
        &mut self,
        delta: [f32; 3],
        particles_coordinated: bool,
        audio_coordinated: bool,
    ) -> Result<(), String> {
        self.shift_local_frame_inner(delta, particles_coordinated, audio_coordinated, None)
    }

    fn shift_local_frame_inner(
        &mut self,
        delta: [f32; 3],
        particles_coordinated: bool,
        audio_coordinated: bool,
        streamed_target: Option<[f64; 3]>,
    ) -> Result<(), String> {
        if self.streamed_bodies.is_some() && streamed_target.is_none() {
            return Err(
                "World origin shifts for streamed sessions require coordinated world frames".into(),
            );
        }
        if let Some(target) = streamed_target {
            if (0..3).any(|i| self.streamed_origin[i] + f64::from(delta[i]) != target[i]) {
                return Err("Streamed origin does not match the requested shift".into());
            }
            if (0..3).any(|i| f64::from(target[i] as f32) != target[i]) {
                return Err("World origin is not representable in authored coordinates".into());
            }
        }
        let unsupported = [
            (
                !particles_coordinated && !self.scene.particle_emitters.is_empty(),
                "particles",
            ),
            (
                !audio_coordinated
                    && (!self.scene.audio_emitters.is_empty()
                        || !self.scene.audio_zones.is_empty()),
                "audio",
            ),
        ];
        if let Some((_, system)) = unsupported.into_iter().find(|(present, _)| *present) {
            return Err(format!(
                "Cannot rebase session with unsupported spatial system: {system}"
            ));
        }
        let shift = |p| crate::spatial_origin::shifted_position(p, delta);
        let scene_cinematic = if streamed_target == Some([0.; 3]) {
            self.streamed_timeline.clone()
        } else if let Some(target) = streamed_target {
            self.streamed_timeline
                .as_ref()
                .map(|timeline| {
                    timeline
                        .shifted_origin(target.map(|v| v as f32))
                        .map(Arc::new)
                })
                .transpose()?
        } else {
            self.scene_cinematic
                .as_ref()
                .map(|timeline| timeline.shifted_origin(delta).map(Arc::new))
                .transpose()?
        };
        let mut scene =
            crate::spatial_origin::shift_scene(&self.scene, delta, scene_cinematic.as_deref())?;
        if let Some(target) = streamed_target {
            if target == [0.; 3] {
                scene.cinematic_timeline = self.streamed_timeline_text.clone();
            }
            scene.scene_camera = self.streamed_camera.map(|mut camera| {
                camera.position =
                    std::array::from_fn(|i| (f64::from(camera.position[i]) - target[i]) as f32);
                camera
            });
        }
        let cinematic = self
            .cinematic
            .as_ref()
            .map(|active| {
                let timeline = match (&self.scene_cinematic, &scene_cinematic) {
                    (Some(old), Some(new)) if Arc::ptr_eq(old, &active.timeline) => new.clone(),
                    _ => Arc::new(active.timeline.shifted_origin(delta)?),
                };
                Ok::<_, String>(SessionCinematic {
                    timeline,
                    player: active.player.clone(),
                    events: active.events.clone(),
                })
            })
            .transpose()?;
        let shift_states =
            |states: &mut std::collections::BTreeMap<u64, crate::dynamics::StreamedBodyState>| {
                for state in states.values_mut() {
                    state.body.position = shift(state.body.position)?;
                }
                Ok::<_, String>(())
            };
        let mut streamed_bodies = self.streamed_bodies.clone();
        if let Some(states) = &mut streamed_bodies {
            shift_states(states)?;
        }
        let mut streamed_initial = self.streamed_initial.clone();
        shift_states(&mut streamed_initial)?;
        let mut character = self.character.clone();
        character.shift_origin(delta)?;
        let previous = shift(self.previous)?;
        let mut colliders = self.colliders.clone();
        if let Some(world) = &mut colliders {
            world.shift_origin(delta)?;
        }
        let mut meshes = self.mesh_collision.clone();
        meshes.shift_origin(delta)?;
        let mut dynamics = self.dynamics.clone();
        if let Some(bodies) = &mut dynamics {
            bodies.shift_origin(delta)?;
        }
        let mut behaviors = self.behaviors.clone();
        if let Some(runtime) = &mut behaviors {
            runtime.shift_origin([f64::from(delta[0]), f64::from(delta[2])])?;
        }
        let vegetation_frame = self
            .vegetation
            .as_ref()
            .map(|v| v.shifted_frame(delta))
            .transpose()?;
        // Moving water uses live scene transforms instead of a cached index.
        let water_index = self
            .water_index
            .as_ref()
            .map(|_| gana_core::WaterSurfaceIndex::new(&scene))
            .transpose()?;
        self.terrain.shift_origin(delta)?;
        self.scene = scene;
        self.streamed_bodies = streamed_bodies;
        self.streamed_initial = streamed_initial;
        if let Some(target) = streamed_target {
            self.streamed_origin = target;
        }
        self.character = character;
        self.previous = previous;
        self.colliders = colliders;
        self.mesh_collision = meshes;
        self.dynamics = dynamics;
        self.behaviors = behaviors;
        if let (Some(vegetation), Some(frame)) = (&mut self.vegetation, vegetation_frame) {
            vegetation.set_frame(frame);
        }
        self.water_index = water_index;
        self.scene_cinematic = scene_cinematic;
        self.cinematic = cinematic;
        Ok(())
    }

    pub fn new(scene: &Scene, spawn: [f32; 3]) -> Result<Self, String> {
        if !scene.box_distance_limits.is_empty() {
            return Self::new_with_colliders(scene, spawn, &scene.box_colliders);
        }
        Self::new_base(scene, spawn, true, None)
    }

    fn new_base(
        scene: &Scene,
        spawn: [f32; 3],
        initialize_globals: bool,
        known_objects: Option<&HashSet<u64>>,
    ) -> Result<Self, String> {
        scene.world_transforms()?;
        let localization = if initialize_globals {
            scene
                .localization_catalog
                .as_deref()
                .map(crate::LocalizationCatalog::decode)
                .transpose()?
        } else {
            None
        };
        let locale = localization
            .as_ref()
            .map(|catalog| catalog.fallback_locale().to_string());
        let mut session = Self {
            scene: scene.clone(),
            clock: FixedClock::new(60., 8)?,
            water_ticks: 0,
            water_waves: scene.water_waves.clone(),
            water_index: Some(gana_core::WaterSurfaceIndex::new(scene)?),
            input: InputMap::default(),
            character: Character::new(spawn)?,
            previous: spawn,
            paused: false,
            alpha: 1.,
            view_yaw: None,
            view_pitch: 0.,
            colliders: None,
            dynamics: None,
            streamed_bodies: None,
            streamed_initial: Default::default(),
            streamed_migrations: Default::default(),
            streamed_origin: [0.; 3],
            streamed_camera: None,
            streamed_timeline: None,
            streamed_timeline_text: None,
            body_objects: Vec::new(),
            kinematic_objects: HashSet::new(),
            box_objects: HashSet::new(),
            mesh_objects: HashSet::new(),
            trigger_overlaps: HashSet::new(),
            trigger_events: Vec::new(),
            terrain: TerrainCollision::new(scene)?,
            vegetation: crate::SceneVegetation::from_scene(
                scene,
                crate::SceneVegetationConfig::default(),
            )?,
            mesh_collision: crate::MeshCollision::default(),
            graph: None,
            graph_definition: None,
            behaviors: None,
            ui: if initialize_globals {
                scene
                    .visual_ui
                    .as_deref()
                    .map(crate::UiDocument::decode)
                    .transpose()?
                    .map(|document| document.tree())
                    .transpose()?
            } else {
                None
            },
            localization,
            locale,
            ui_events: VecDeque::new(),
            pending_ui_clicks: VecDeque::new(),
            graph_signals: Vec::new(),
            audio_interactions: Vec::new(),
            scene_cinematic: if initialize_globals {
                scene
                    .cinematic_timeline
                    .as_deref()
                    .map(crate::CinematicTimeline::decode)
                    .transpose()?
                    .map(Arc::new)
            } else {
                None
            },
            cinematic: None,
        };
        session.localize_ui()?;
        scene.validate_mesh_ray_colliders()?;
        session.set_mesh_colliders(&scene.mesh_ray_colliders)?;
        if initialize_globals {
            if let Some(text) = &scene.visual_graph {
                session.attach_graph_inner(&Graph::decode(text)?, known_objects)?;
            }
        }
        Ok(session)
    }

    pub fn new_with_colliders(
        scene: &Scene,
        spawn: [f32; 3],
        boxes: &[BoxCollider],
    ) -> Result<Self, String> {
        Self::new_with_colliders_inner(scene, spawn, boxes, true, None)
    }

    /// Start with an authoritative world inventory for graph object references.
    pub fn new_streamed_with_colliders(
        scene: &Scene,
        spawn: [f32; 3],
        known_objects: &HashSet<u64>,
    ) -> Result<Self, String> {
        Self::validate_streamed_static_scene(scene)?;
        let mut session = Self::new_with_colliders_inner(
            scene,
            spawn,
            &scene.box_colliders,
            true,
            Some(known_objects),
        )?;
        session.streamed_bodies = Some(Default::default());
        session.streamed_camera = scene.scene_camera;
        session.streamed_timeline = session.scene_cinematic.clone();
        session.streamed_timeline_text = scene.cinematic_timeline.clone();
        session.streamed_initial = Self::initial_streamed_bodies(session.dynamics.as_ref());
        Ok(session)
    }

    fn initial_streamed_bodies(
        dynamics: Option<&BoxDynamics>,
    ) -> std::collections::BTreeMap<u64, crate::dynamics::StreamedBodyState> {
        dynamics
            .into_iter()
            .flat_map(BoxDynamics::bodies)
            .filter_map(|body| Some((body.id, dynamics?.streamed_state(body.id)?)))
            .collect()
    }

    /// Record the authored source of a body crossing a cell boundary. The
    /// streaming host must retain that source while the body is active.
    pub fn register_streamed_body_migration(
        &mut self,
        id: u64,
        source: gana_core::CellCoord,
        catalog: &gana_core::WorldCellCatalog,
    ) -> Result<(), String> {
        if self.streamed_bodies.is_none() || catalog.coverage(source).is_none() {
            return Err("Invalid streamed body source".into());
        }
        if let Some(&previous) = self.streamed_migrations.get(&id) {
            return if previous == source {
                Ok(())
            } else {
                Err("Streamed body source changed".into())
            };
        }
        let initial = self
            .streamed_initial
            .get(&id)
            .ok_or("Missing authored streamed body")?;
        let body = self
            .dynamics
            .as_ref()
            .and_then(|d| d.body(id))
            .ok_or("Missing resident streamed body")?;
        let partition = gana_core::WorldPartition::new(catalog.cell_size())?;
        let cell_at = |p: [f32; 3]| self.streamed_cell_at(&partition, p);
        if cell_at(initial.body.position)? != source || cell_at(body.position)? == source {
            return Err("Streamed body does not cross its authored source cell".into());
        }
        self.streamed_migrations.insert(id, source);
        Ok(())
    }

    /// Resolve a local streamed position against the global cell catalog.
    pub fn streamed_world_position(&self, position: [f32; 3]) -> Result<[f64; 3], String> {
        if self.streamed_bodies.is_none() {
            return Err("Session is not streamed".into());
        }
        let world = std::array::from_fn(|i| self.streamed_origin[i] + f64::from(position[i]));
        if !world.iter().all(|v| v.is_finite()) {
            return Err("Invalid streamed position".into());
        }
        Ok(world)
    }

    fn streamed_cell_at(
        &self,
        partition: &gana_core::WorldPartition,
        position: [f32; 3],
    ) -> Result<gana_core::CellCoord, String> {
        let world = self.streamed_world_position(position)?;
        partition.cell_at([world[0], world[2]])
    }

    /// Return current or suspended positions for registered migrating bodies.
    pub fn streamed_body_migrations(&self) -> Result<Vec<StreamedBodyMigration>, String> {
        self.streamed_migrations
            .iter()
            .map(|(&id, &source)| {
                let position = self
                    .dynamics
                    .as_ref()
                    .and_then(|d| d.body(id))
                    .map(|b| b.position)
                    .or_else(|| {
                        self.streamed_bodies
                            .as_ref()?
                            .get(&id)
                            .map(|s| s.body.position)
                    })
                    .ok_or("Missing migrating streamed body state")?;
                Ok(StreamedBodyMigration {
                    id,
                    source,
                    position,
                })
            })
            .collect()
    }

    fn new_with_colliders_inner(
        scene: &Scene,
        spawn: [f32; 3],
        boxes: &[BoxCollider],
        initialize_globals: bool,
        known_objects: Option<&HashSet<u64>>,
    ) -> Result<Self, String> {
        let mut session = Self::new_base(scene, spawn, initialize_globals, known_objects)?;
        let mut world = CollisionWorld::default();
        let mut static_boxes = Vec::new();
        let mut dynamics = BoxDynamics::default();
        dynamics.set_continuous_pairs(scene.continuous_box_collisions);
        scene.validate_box_distance_limits()?;
        scene.validate_box_collision_filters()?;
        dynamics.set_collision_filters(&scene.box_collision_filters)?;
        let mut seen = std::collections::HashSet::new();
        let objects: std::collections::HashMap<_, _> = scene
            .objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o.id, (i, o)))
            .collect();
        let parents: HashSet<_> = scene.objects.iter().filter_map(|o| o.parent).collect();
        for &collider in boxes {
            collider.validate()?;
            if !seen.insert(collider.object) || seen.len() > 4096 {
                return Err("Duplicate collider or collider limit reached".into());
            }
            if let Some(body) = collider.body {
                let &(index, object) = objects
                    .get(&collider.object)
                    .ok_or("Missing dynamic box object")?;
                if object.parent.is_some()
                    || parents.contains(&object.id)
                    || object.mesh.is_some_and(|id| scene.terrain(id).is_some())
                    || object.transform.rotation.iter().any(|v| *v != 0.)
                    || object
                        .transform
                        .scale
                        .iter()
                        .any(|v| !(0.001..=1000.).contains(v))
                {
                    return Err(
                        "Dynamic boxes require an unrotated leaf root with positive scale and no terrain".into(),
                    );
                }
                dynamics.insert(DynamicBox {
                    id: collider.object,
                    position: object.transform.position,
                    velocity: [0.; 3],
                    half_extents: std::array::from_fn(|i| {
                        collider.half_extents[i] * object.transform.scale[i]
                    }),
                    mass: body.mass,
                    restitution: body.restitution,
                    friction: body.friction,
                })?;
                dynamics.set_buoyancy(collider.object, body.buoyancy)?;
                session.body_objects.push((index, collider.object));
            } else {
                static_boxes.push(collider);
            }
        }
        let mut anchors = HashSet::new();
        if !scene.box_distance_limits.is_empty() {
            let transforms = scene.world_transforms()?;
            for id in scene
                .box_distance_limits
                .iter()
                .flat_map(|limit| [limit.a, limit.b])
            {
                if dynamics.body(id).is_some() || anchors.contains(&id) {
                    continue;
                }
                if !static_boxes
                    .iter()
                    .any(|collider| collider.object == id && !collider.trigger)
                {
                    return Err("Missing solid distance anchor".into());
                }
                let &(index, _) = objects.get(&id).ok_or("Missing distance anchor object")?;
                dynamics.insert_distance_anchor(id, transforms[index].translation)?;
                anchors.insert(id);
            }
        }
        for limit in &scene.box_distance_limits {
            dynamics.add_distance_limit(crate::DistanceLimitJoint {
                a: limit.a,
                b: limit.b,
                min_distance: limit.min_distance,
                max_distance: limit.max_distance,
            })?;
        }
        session.box_objects = seen;
        session.trigger_events = world.sync(scene, &static_boxes)?;
        if session.trigger_events.len() > MAX_PENDING_TRIGGERS {
            return Err("Too many pending trigger events".into());
        }
        // Dynamic bodies are leaf roots, so only a water body itself can move
        // a water surface. Fall back to live transforms in that case.
        if session
            .body_objects
            .iter()
            .any(|&(index, _)| scene.objects[index].mesh == Some(gana_core::water_mesh_id()))
        {
            session.water_index = None;
        }
        let dynamic = if session.body_objects.is_empty() {
            None
        } else {
            session.dynamics = Some(dynamics);
            session
                .dynamics
                .as_ref()
                .map(CollisionWorld::dynamic_queries)
        };
        Self::collect_triggers(
            &world,
            dynamic.as_ref(),
            &session.character,
            &[],
            None,
            &mut session.trigger_overlaps,
            &mut session.trigger_events,
        )?;
        session
            .trigger_events
            .sort_by_key(|e| (e.trigger, e.other, e.entered));
        session.colliders = Some(world);
        Ok(session)
    }

    /// Inspect the current state of a resident dynamic box.
    pub fn box_state(&self, id: u64) -> Option<DynamicBox> {
        self.dynamics.as_ref()?.body(id).copied()
    }

    /// Set a dynamic box's world-space velocity for subsequent simulation ticks.
    pub fn set_box_velocity(&mut self, id: u64, velocity: [f32; 3]) -> Result<(), String> {
        self.dynamics
            .as_mut()
            .ok_or("Session has no dynamic boxes")?
            .set_velocity(id, velocity)
    }

    /// Apply a world-space linear impulse to a dynamic box.
    pub fn apply_box_impulse(&mut self, id: u64, impulse: [f32; 3]) -> Result<(), String> {
        self.dynamics
            .as_mut()
            .ok_or("Session has no dynamic boxes")?
            .apply_impulse(id, impulse)
    }

    /// Add a runtime-only distance constraint between dynamic boxes.
    pub fn add_distance_joint(&mut self, joint: crate::DistanceJoint) -> Result<(), String> {
        self.dynamics
            .as_mut()
            .ok_or("Session has no dynamic boxes")?
            .add_distance_joint(joint)
    }

    pub fn remove_distance_joint(&mut self, a: u64, b: u64) -> Option<crate::DistanceJoint> {
        self.dynamics.as_mut()?.remove_distance_joint(a, b)
    }

    /// Inspect the current runtime constraints without changing the scene.
    pub fn distance_joint_diagnostics(&self) -> Vec<crate::DistanceJointDiagnostic> {
        self.dynamics
            .as_ref()
            .map_or_else(Vec::new, BoxDynamics::distance_joint_diagnostics)
    }

    /// Add a runtime-only distance interval. One endpoint may be a solid
    /// stationary scene box. Failed additions leave the session unchanged.
    pub fn add_distance_limit(&mut self, joint: crate::DistanceLimitJoint) -> Result<(), String> {
        let mut next = self
            .dynamics
            .as_ref()
            .ok_or("Session has no dynamic boxes")?
            .clone();
        let mut transforms = None;
        for id in [joint.a, joint.b] {
            if next.body(id).is_some() || next.has_distance_anchor(id) {
                continue;
            }
            if !self
                .scene
                .box_colliders
                .iter()
                .any(|c| c.object == id && c.body.is_none() && !c.trigger)
                || !self.box_objects.contains(&id)
            {
                return Err("Missing solid distance anchor".into());
            }
            if transforms.is_none() {
                transforms = Some(self.scene.world_transforms()?);
            }
            let index = self
                .scene
                .objects
                .iter()
                .position(|o| o.id == id)
                .ok_or("Missing distance anchor object")?;
            next.insert_distance_anchor(id, transforms.as_ref().unwrap()[index].translation)?;
        }
        next.add_distance_limit(joint)?;
        self.dynamics = Some(next);
        Ok(())
    }

    pub fn remove_distance_limit(&mut self, a: u64, b: u64) -> Option<crate::DistanceLimitJoint> {
        let dynamics = self.dynamics.as_mut()?;
        let removed = dynamics.remove_distance_limit(a, b)?;
        dynamics.prune_distance_anchors();
        Some(removed)
    }

    pub fn distance_limit_diagnostics(&self) -> Vec<crate::DistanceLimitDiagnostic> {
        self.dynamics
            .as_ref()
            .map_or_else(Vec::new, BoxDynamics::distance_limit_diagnostics)
    }

    /// Configure runtime box constraint passes. The default is four.
    pub fn set_box_solver_iterations(&mut self, iterations: u8) -> Result<(), String> {
        self.dynamics
            .as_mut()
            .ok_or("Session has no dynamic boxes")?
            .set_solver_iterations(iterations)
    }

    /// Opt in to continuous collision detection between dynamic boxes for this session.
    pub fn set_continuous_box_pairs(&mut self, enabled: bool) -> Result<(), String> {
        let dynamics = self
            .dynamics
            .as_mut()
            .ok_or("Session has no dynamic boxes")?;
        dynamics.set_continuous_pairs(enabled);
        Ok(())
    }

    /// Validate global presentation data used by streamed gameplay.
    pub fn validate_streamed_static_scene(scene: &Scene) -> Result<(), String> {
        if let Some(timeline) = &scene.cinematic_timeline {
            crate::CinematicTimeline::decode(timeline)?;
        }
        if let Some(camera) = scene.scene_camera {
            camera.validate()?;
        }
        if let Some(text) = &scene.visual_graph {
            Graph::decode(text)?;
        }
        Ok(())
    }

    /// Replace resident static geometry transactionally while retaining the
    /// character, input, fixed clock, water time and pending trigger events.
    /// Authored object edits are replaced by the supplied snapshot.
    pub fn replace_streamed_static_scene(&mut self, scene: &Scene) -> Result<(), String> {
        if self.streamed_bodies.is_none() {
            Self::validate_streamed_static_scene(scene)?;
        }
        if self.scene.visual_graph != scene.visual_graph
            || self.scene.visual_ui != scene.visual_ui
            || self.scene.localization_catalog != scene.localization_catalog
            || self.scene.cinematic_timeline != scene.cinematic_timeline
            || self.scene.scene_camera != scene.scene_camera
            || self.scene.vegetation_profile != scene.vegetation_profile
            || self.scene.vegetation_mesh_bindings != scene.vegetation_mesh_bindings
        {
            return Err(
                "Global graph, UI and localization must remain unchanged during streaming".into(),
            );
        }
        let authored_graph = scene
            .visual_graph
            .as_deref()
            .map(Graph::decode)
            .transpose()?
            .map(|g| g.encode())
            .transpose()?;
        if self.graph_definition != authored_graph {
            return Err("The active graph differs from the streamed world graph".into());
        }
        if (self.streamed_bodies.is_none()
            && (self.dynamics.is_some() || scene.box_colliders.iter().any(|c| c.body.is_some())))
            || self.behaviors.is_some()
        {
            return Err("Session contains stateful systems unsupported by static streaming".into());
        }
        // Global graph, UI and locale already belong to this session. Avoid
        // restarting them while rebuilding the resident collision indexes.
        let mut candidate = Self::new_with_colliders_inner(
            scene,
            self.character.position,
            &scene.box_colliders,
            false,
            None,
        )?;
        let mut archived = self.streamed_bodies.clone();
        let initial = if archived.is_some() {
            Self::initial_streamed_bodies(candidate.dynamics.as_ref())
        } else {
            Default::default()
        };
        if let Some(archived) = &mut archived {
            let previous = self.dynamics.as_ref();
            if let Some(previous) = previous {
                previous.validate_stream_constraints(&self.scene)?;
            }
            let mut next = candidate.dynamics.take().unwrap_or_default();
            if let Some(previous) = previous {
                next.copy_stream_settings(previous);
            }
            for body in previous.into_iter().flat_map(BoxDynamics::bodies) {
                if next.body(body.id).is_none() {
                    archived.insert(
                        body.id,
                        previous
                            .and_then(|d| d.streamed_state(body.id))
                            .ok_or("Missing streamed body state")?,
                    );
                }
            }
            let ids: Vec<_> = next.bodies().map(|body| body.id).collect();
            for id in ids {
                let state = previous
                    .and_then(|d| d.streamed_state(id))
                    .or_else(|| archived.remove(&id));
                if let Some(state) = state {
                    next.restore_streamed_state(state)?;
                }
            }
            if archived.len() + next.bodies().count() > crate::dynamics::MAX_STREAMED_BODIES {
                return Err("Streamed physics body budget exceeded".into());
            }
            if previous.is_some() || next.bodies().next().is_some() {
                candidate.dynamics = Some(next);
            }
            candidate.apply_bodies();
        }
        let world = candidate
            .colliders
            .as_ref()
            .ok_or("Missing static collision world")?;
        let mut overlaps = self.trigger_overlaps.clone();
        let mut events = self.trigger_events.clone();
        let dynamic = candidate
            .dynamics
            .as_ref()
            .map(CollisionWorld::dynamic_queries);
        Self::collect_triggers(
            world,
            dynamic.as_ref(),
            &self.character,
            &[],
            None,
            &mut overlaps,
            &mut events,
        )?;
        // Keep generated vegetation and upload history when only non-terrain
        // cells change. A changed surface requires budgeted regeneration.
        if self.vegetation.is_some() && !Self::same_streamed_terrain(&self.scene, scene)? {
            if let Some(vegetation) = &mut self.vegetation {
                vegetation.invalidate_bounds([-f64::MAX; 2], [f64::MAX; 2])?;
            }
        }
        self.scene = candidate.scene;
        self.dynamics = candidate.dynamics;
        self.streamed_bodies = archived;
        self.streamed_initial = initial;
        self.body_objects = candidate.body_objects;
        self.kinematic_objects.clear();
        if let Some(intensity) = self.graph_state().and_then(GraphState::sun_intensity) {
            self.scene.lighting.intensity = intensity;
        }
        self.terrain = candidate.terrain;
        self.colliders = candidate.colliders;
        self.box_objects = candidate.box_objects;
        self.mesh_collision = candidate.mesh_collision;
        self.mesh_objects = candidate.mesh_objects;
        self.water_index = candidate.water_index;
        self.trigger_overlaps = overlaps;
        self.trigger_events = events;
        Ok(())
    }

    fn same_streamed_terrain(a: &Scene, b: &Scene) -> Result<bool, String> {
        if a.terrains.len() != b.terrains.len()
            || a.terrains
                .iter()
                .zip(&b.terrains)
                .any(|(x, y)| x.mesh != y.mesh || !x.field.shares_storage(&y.field))
        {
            return Ok(false);
        }
        let surfaces = |scene: &Scene| -> Result<Vec<_>, String> {
            Ok(scene
                .objects
                .iter()
                .zip(scene.world_transforms()?)
                .filter(|(o, _)| o.mesh.is_some_and(|id| scene.terrain(id).is_some()))
                .map(|(o, transform)| (o.id, o.mesh, transform))
                .collect())
        };
        Ok(surfaces(a)? == surfaces(b)?)
    }

    /// Wave time advances with successful simulation ticks and survives pauses.
    pub fn water_seconds(&self) -> f64 {
        self.water_ticks as f64 / 60.
    }

    pub fn water_waves(&self) -> &gana_core::WaterWaves {
        &self.water_waves
    }

    /// Replace the shared wave field for this play session only.
    pub fn set_water_waves(&mut self, waves: gana_core::WaterWaves) {
        self.water_waves = waves;
    }

    /// Enable or disable approximate water forces for a dynamic box in this session.
    pub fn set_body_buoyancy(
        &mut self,
        id: u64,
        settings: Option<crate::Buoyancy>,
    ) -> Result<(), String> {
        self.dynamics
            .as_mut()
            .ok_or("No dynamic boxes in session")?
            .set_buoyancy(id, settings)
    }

    pub fn water_at(&self, point: [f32; 3]) -> Result<Option<gana_core::WaterHit>, String> {
        match &self.water_index {
            Some(index) => index.water_wave_at(point, self.water_seconds(), &self.water_waves),
            None => self
                .scene
                .water_wave_at(point, self.water_seconds(), &self.water_waves),
        }
    }

    /// Prepare a presentation frame from the session's cached terrain. This
    /// does not advance simulation or submit graphics commands.
    pub fn prepare_vegetation(
        &mut self,
        observers: &[[f64; 2]],
        density: impl FnMut(f64, f64) -> f64,
    ) -> Result<Option<crate::SceneVegetationFrame>, String> {
        self.vegetation
            .as_mut()
            .map(|vegetation| vegetation.update(&self.scene, &self.terrain, observers, density))
            .transpose()
    }

    /// Build presentation batches without changing the session's device upload history.
    pub fn prepare_vegetation_batches(
        &mut self,
        observers: &[[f64; 2]],
        density: impl FnMut(f64, f64) -> f64,
    ) -> Result<Option<crate::SceneVegetationBatches>, String> {
        self.vegetation
            .as_mut()
            .map(|v| v.update_batches(&self.scene, &self.terrain, observers, density))
            .transpose()
    }

    /// Prepare vegetation for a local-space camera frustum.
    pub fn prepare_vegetation_in_frustum(
        &mut self,
        observers: &[[f64; 2]],
        density: impl FnMut(f64, f64) -> f64,
        frustum: &crate::ViewFrustum,
    ) -> Result<Option<crate::SceneVegetationBatches>, String> {
        self.vegetation
            .as_mut()
            .map(|v| {
                v.update_batches_in_frustum(&self.scene, &self.terrain, observers, density, frustum)
            })
            .transpose()
    }

    /// Prepare and submit vegetation to the supplied device. Simulation
    /// remains independent of presentation and device errors.
    pub fn submit_vegetation(
        &mut self,
        observers: &[[f64; 2]],
        density: impl FnMut(f64, f64) -> f64,
        device: &mut impl crate::InstanceBufferDevice,
    ) -> Result<Option<crate::SceneVegetationFrame>, String> {
        self.vegetation
            .as_mut()
            .map(|vegetation| {
                vegetation.update_and_submit(&self.scene, &self.terrain, observers, density, device)
            })
            .transpose()
    }

    /// Force complete vegetation uploads after the graphics device is lost.
    pub fn invalidate_vegetation_device_state(&mut self) {
        if let Some(vegetation) = &mut self.vegetation {
            vegetation.invalidate_device_state();
        }
    }

    pub fn release_vegetation_device(
        &mut self,
        device: &mut impl crate::InstanceBufferDevice,
    ) -> Result<(), String> {
        self.vegetation
            .as_mut()
            .map_or(Ok(()), |v| v.release_device(device))
    }

    /// Release tracked vegetation buffers before disposing of the graphics consumer.
    pub fn release_vegetation(&mut self) -> Vec<crate::InstanceBufferUpdate> {
        self.vegetation
            .as_mut()
            .map_or_else(Vec::new, |v| v.release())
    }

    /// The world-space origin used to place vegetation in this session.
    pub fn vegetation_origin(&self) -> Option<[f64; 3]> {
        self.vegetation.as_ref().map(|v| v.origin())
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// Objects whose transforms can change through the session's movement APIs.
    pub fn moving_render_objects(&self) -> impl Iterator<Item = &gana_core::SceneObject> {
        self.body_objects
            .iter()
            .map(|(index, _)| *index)
            .chain(self.kinematic_objects.iter().copied())
            .map(|index| &self.scene.objects[index])
    }

    /// Move visual-only root leaf objects in the play snapshot as one validated batch.
    /// Objects with collision, terrain or water require their own simulation path.
    pub fn set_kinematic_positions(&mut self, positions: &[(u64, [f32; 3])]) -> Result<(), String> {
        let indices: std::collections::HashMap<_, _> = self
            .scene
            .objects
            .iter()
            .enumerate()
            .map(|(i, object)| (object.id, i))
            .collect();
        let parents: HashSet<_> = self
            .scene
            .objects
            .iter()
            .filter_map(|object| object.parent)
            .collect();
        let mut seen = HashSet::new();
        let mut updates = Vec::with_capacity(positions.len());
        for &(id, position) in positions {
            let &index = indices.get(&id).ok_or("Unknown kinematic object")?;
            let object = &self.scene.objects[index];
            if !seen.insert(id)
                || !position.iter().all(|v| v.is_finite())
                || object.parent.is_some()
                || parents.contains(&id)
                || self.box_objects.contains(&id)
                || self.mesh_objects.contains(&id)
                || self.scene.box_colliders.iter().any(|c| c.object == id)
                || object.mesh.is_some_and(|mesh| {
                    self.scene.terrain(mesh).is_some() || mesh == gana_core::water_mesh_id()
                })
            {
                return Err("Kinematic movement requires a visual-only root leaf".into());
            }
            updates.push((index, position));
        }
        for (index, position) in updates {
            self.scene.objects[index].transform.position = position;
            self.kinematic_objects.insert(index);
        }
        Ok(())
    }

    fn localize_ui(&mut self) -> Result<usize, String> {
        match (&mut self.ui, &self.localization, &self.locale) {
            (Some(ui), Some(catalog), Some(locale)) => ui.localize(catalog, locale),
            _ => Ok(0),
        }
    }

    /// Switch the active locale without resetting UI input or graph visibility.
    pub fn set_locale(&mut self, locale: &str) -> Result<usize, String> {
        let locale = crate::localization::locale(locale)?;
        if self.localization.is_none() {
            return Err("Scene has no localization catalog".into());
        }
        let previous = self.locale.replace(locale);
        match self.localize_ui() {
            Ok(missing) => Ok(missing),
            Err(error) => {
                self.locale = previous;
                Err(error)
            }
        }
    }

    pub fn locale(&self) -> Option<&str> {
        self.locale.as_deref()
    }

    pub fn translate(&self, key: &str, count: Option<i64>) -> Result<&str, String> {
        let catalog = self
            .localization
            .as_ref()
            .ok_or("Scene has no localization catalog")?;
        catalog.translate(
            self.locale.as_deref().ok_or("No active locale")?,
            key,
            count,
        )
    }

    /// Access the scene UI for layout and input during play.
    pub fn ui_mut(&mut self) -> Option<&mut crate::UiTree> {
        self.ui.as_mut()
    }

    pub fn ui(&self) -> Option<&crate::UiTree> {
        self.ui.as_ref()
    }

    /// Apply input to the scene UI and queue resulting events in arrival order.
    pub fn ui_input(&mut self, input: crate::UiInput) -> Option<crate::UiEvent> {
        if self.paused && input != crate::UiInput::CancelPointer {
            return None;
        }
        let ui = self.ui.as_mut()?;
        let event = match input {
            crate::UiInput::PointerDown(p) => ui.pointer_down(p),
            crate::UiInput::PointerUp(p) => ui.pointer_up(p),
            crate::UiInput::FocusNext => ui.focus_next(),
            crate::UiInput::Activate => ui.activate_focus(),
            crate::UiInput::CancelPointer => {
                ui.cancel_pointer();
                None
            }
        };
        if let Some(event) = event {
            if self.ui_events.len() == MAX_UI_EVENTS {
                self.ui_events.pop_front();
            }
            self.ui_events.push_back(event);
            if let crate::UiEvent::Click(id) = event {
                if self.graph.is_some() {
                    if self.pending_ui_clicks.len() == MAX_UI_EVENTS {
                        self.pending_ui_clicks.pop_front();
                    }
                    self.pending_ui_clicks.push_back(id);
                }
            }
        }
        event
    }

    pub fn drain_ui_events(&mut self) -> impl Iterator<Item = crate::UiEvent> + '_ {
        self.ui_events.drain(..)
    }

    /// Replace static mesh ray colliders after validating all selected objects.
    pub fn set_mesh_colliders(&mut self, objects: &[u64]) -> Result<(), String> {
        if objects
            .iter()
            .any(|id| self.body_objects.iter().any(|(_, body)| body == id))
        {
            return Err("Dynamic bodies cannot use static mesh colliders".into());
        }
        let collision = crate::MeshCollision::from_scene(&self.scene, objects)?;
        self.mesh_collision = collision;
        self.mesh_objects = objects.iter().copied().collect();
        Ok(())
    }

    /// Query box bodies and explicitly registered static meshes. Terrain uses its own surface queries.
    pub fn raycast_colliders(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Option<crate::ColliderHit>, String> {
        let mut best = self
            .mesh_collision
            .raycast(origin, direction, distance, exclude)?;
        let mut consider = |hit: Option<crate::ColliderHit>| {
            if let Some(hit) = hit {
                if best.is_none_or(|old| (hit.distance, hit.object) < (old.distance, old.object)) {
                    best = Some(hit);
                }
            }
        };
        if let Some(world) = &self.colliders {
            consider(world.raycast(origin, direction, distance, include_triggers, exclude)?);
        }
        if let Some(bodies) = &self.dynamics {
            let world = CollisionWorld::dynamic_queries(bodies);
            consider(world.raycast(origin, direction, distance, include_triggers, exclude)?);
        }
        Ok(best)
    }

    /// Find the deepest non-trigger overlap across the scene collision sources.
    pub fn overlap_box_scene(
        &self,
        center: [f32; 3],
        half: [f32; 3],
        exclude: Option<u64>,
    ) -> Result<Option<crate::BoxOverlap>, String> {
        let mut best = self.mesh_collision.overlap_box(center, half, exclude)?;
        let mut consider = |hit: Option<crate::BoxOverlap>| {
            if let Some(hit) = hit {
                if best.is_none_or(|h| {
                    hit.depth > h.depth || (hit.depth == h.depth && hit.object < h.object)
                }) {
                    best = Some(hit);
                }
            }
        };
        if let Some(world) = &self.colliders {
            consider(world.overlap_box(center, half, exclude)?);
        }
        if let Some(bodies) = &self.dynamics {
            consider(CollisionWorld::dynamic_queries(bodies).overlap_box(center, half, exclude)?);
        }
        consider(self.terrain.overlap_box(center, half, exclude)?);
        Ok(best)
    }

    /// Return the deepest overlap per object, ordered by depth then ID.
    /// Triggers are excluded, and multiple collision representations of an
    /// object are reduced to their deepest overlap.
    pub fn overlap_box_scene_all(
        &self,
        center: [f32; 3],
        half: [f32; 3],
        exclude: Option<u64>,
    ) -> Result<Vec<crate::BoxOverlap>, String> {
        self.overlap_box_scene_all_filtered(center, half, false, exclude)
    }

    /// Collect scene box overlaps with optional trigger inclusion.
    pub fn overlap_box_scene_all_filtered(
        &self,
        center: [f32; 3],
        half: [f32; 3],
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Vec<crate::BoxOverlap>, String> {
        let mut hits = self.mesh_collision.overlap_box_all(center, half, exclude)?;
        if let Some(world) = &self.colliders {
            hits.extend(world.overlap_box_all_filtered(center, half, include_triggers, exclude)?);
        }
        if let Some(bodies) = &self.dynamics {
            hits.extend(
                CollisionWorld::dynamic_queries(bodies).overlap_box_all(center, half, exclude)?,
            );
        }
        hits.extend(self.terrain.overlap_box_all(center, half, exclude)?);
        hits.sort_by(|a, b| b.depth.total_cmp(&a.depth).then(a.object.cmp(&b.object)));
        let mut seen = std::collections::HashSet::new();
        hits.retain(|hit| seen.insert(hit.object));
        Ok(hits)
    }

    /// Return the deepest sphere penetration per object, ordered by depth and ID.
    /// Meshes and terrain are treated as two-sided surfaces.
    pub fn overlap_sphere_scene_all(
        &self,
        center: [f32; 3],
        radius: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Vec<crate::SphereOverlap>, String> {
        let mut hits = self
            .mesh_collision
            .overlap_sphere_all(center, radius, exclude)?;
        if let Some(world) = &self.colliders {
            hits.extend(world.overlap_sphere_all(center, radius, include_triggers, exclude)?);
        }
        if let Some(bodies) = &self.dynamics {
            hits.extend(CollisionWorld::dynamic_queries(bodies).overlap_sphere_all(
                center,
                radius,
                include_triggers,
                exclude,
            )?);
        }
        hits.extend(self.terrain.overlap_sphere_all(center, radius, exclude)?);
        hits.sort_by(|a, b| b.depth.total_cmp(&a.depth).then(a.object.cmp(&b.object)));
        let mut seen = std::collections::HashSet::new();
        hits.retain(|hit| seen.insert(hit.object));
        Ok(hits)
    }

    /// Sweep against boxes, registered static meshes and terrain.
    pub fn boxcast_scene(
        &self,
        center: [f32; 3],
        half: [f32; 3],
        direction: [f32; 3],
        distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Option<crate::BoxCastHit>, String> {
        let mut best = self
            .mesh_collision
            .cast_box(center, half, direction, distance, exclude)?;
        let mut consider = |hit: Option<crate::BoxCastHit>| {
            if let Some(hit) = hit {
                if best.is_none_or(|old| (hit.distance, hit.object) < (old.distance, old.object)) {
                    best = Some(hit);
                }
            }
        };
        if let Some(world) = &self.colliders {
            consider(world.cast_box(
                center,
                half,
                direction,
                distance,
                include_triggers,
                exclude,
            )?);
        }
        if let Some(bodies) = &self.dynamics {
            consider(CollisionWorld::dynamic_queries(bodies).cast_box(
                center,
                half,
                direction,
                distance,
                include_triggers,
                exclude,
            )?);
        }
        consider(
            self.terrain
                .cast_box(center, half, direction, distance, exclude)?,
        );
        Ok(best)
    }

    /// Return the first box contact per object, sorted by distance and ID.
    /// Multiple collider representations of one object are collapsed.
    pub fn boxcast_scene_all(
        &self,
        center: [f32; 3],
        half: [f32; 3],
        direction: [f32; 3],
        distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Vec<crate::BoxCastHit>, String> {
        let mut hits = self
            .mesh_collision
            .cast_box_all(center, half, direction, distance, exclude)?;
        if let Some(world) = &self.colliders {
            hits.extend(world.cast_box_all(
                center,
                half,
                direction,
                distance,
                include_triggers,
                exclude,
            )?);
        }
        if let Some(bodies) = &self.dynamics {
            hits.extend(CollisionWorld::dynamic_queries(bodies).cast_box_all(
                center,
                half,
                direction,
                distance,
                include_triggers,
                exclude,
            )?);
        }
        hits.extend(
            self.terrain
                .cast_box_all(center, half, direction, distance, exclude)?,
        );
        hits.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.object.cmp(&b.object))
        });
        let mut seen = std::collections::HashSet::new();
        hits.retain(|hit| seen.insert(hit.object));
        Ok(hits)
    }

    /// Sweep against boxes and registered static meshes. Terrain is queried separately.
    /// Initial box or mesh surface penetration returns distance zero.
    pub fn spherecast_colliders(
        &self,
        center: [f32; 3],
        radius: f32,
        direction: [f32; 3],
        distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Option<crate::SphereCastHit>, String> {
        let mut best = self
            .mesh_collision
            .cast_sphere(center, radius, direction, distance, exclude)?;
        let mut consider = |world: &CollisionWorld| -> Result<(), String> {
            if let Some(hit) = world.cast_sphere(
                center,
                radius,
                direction,
                distance,
                include_triggers,
                exclude,
            )? {
                if best.is_none_or(|old| (hit.distance, hit.object) < (old.distance, old.object)) {
                    best = Some(hit);
                }
            }
            Ok(())
        };
        if let Some(world) = &self.colliders {
            consider(world)?;
        }
        if let Some(bodies) = &self.dynamics {
            consider(&CollisionWorld::dynamic_queries(bodies))?;
        }
        Ok(best)
    }

    /// Sweep against terrain, boxes and registered meshes in world space.
    pub fn spherecast_scene(
        &self,
        center: [f32; 3],
        radius: f32,
        direction: [f32; 3],
        distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Option<crate::SphereCastHit>, String> {
        let colliders = self.spherecast_colliders(
            center,
            radius,
            direction,
            distance,
            include_triggers,
            exclude,
        )?;
        let terrain = self
            .terrain
            .cast_sphere(center, radius, direction, distance, exclude)?;
        Ok(match (colliders, terrain) {
            (Some(a), Some(b)) => Some(if (a.distance, a.object) <= (b.distance, b.object) {
                a
            } else {
                b
            }),
            (a, b) => a.or(b),
        })
    }

    /// Return the first sphere contact per object across the scene.
    /// Results are sorted by distance and object ID, with duplicate objects
    /// collapsed to their nearest contact.
    pub fn spherecast_scene_all(
        &self,
        center: [f32; 3],
        radius: f32,
        direction: [f32; 3],
        distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Vec<crate::SphereCastHit>, String> {
        let mut hits = self
            .mesh_collision
            .cast_sphere_all(center, radius, direction, distance, exclude)?;
        if let Some(world) = &self.colliders {
            hits.extend(world.cast_sphere_all(
                center,
                radius,
                direction,
                distance,
                include_triggers,
                exclude,
            )?);
        }
        if let Some(bodies) = &self.dynamics {
            hits.extend(CollisionWorld::dynamic_queries(bodies).cast_sphere_all(
                center,
                radius,
                direction,
                distance,
                include_triggers,
                exclude,
            )?);
        }
        hits.extend(
            self.terrain
                .cast_sphere_all(center, radius, direction, distance, exclude)?,
        );
        hits.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.object.cmp(&b.object))
        });
        let mut seen = std::collections::HashSet::new();
        hits.retain(|hit| seen.insert(hit.object));
        Ok(hits)
    }

    /// Raycast boxes, registered meshes and terrain in world space.
    pub fn raycast_scene(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Option<crate::ColliderHit>, String> {
        let colliders =
            self.raycast_colliders(origin, direction, distance, include_triggers, exclude)?;
        let terrain = self.terrain.raycast(origin, direction, distance, exclude)?;
        Ok(match (colliders, terrain) {
            (Some(a), Some(b)) => Some(if (a.distance, a.object) <= (b.distance, b.object) {
                a
            } else {
                b
            }),
            (a, b) => a.or(b),
        })
    }

    /// Return the nearest hit per object across boxes, meshes and terrain.
    /// Results are sorted by distance, then object ID. Objects represented by
    /// multiple collider types appear only once.
    pub fn raycast_scene_all(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Vec<crate::ColliderHit>, String> {
        let mut hits = self
            .mesh_collision
            .raycast_all(origin, direction, distance, exclude)?;
        if let Some(world) = &self.colliders {
            hits.extend(world.raycast_all(
                origin,
                direction,
                distance,
                include_triggers,
                exclude,
            )?);
        }
        if let Some(bodies) = &self.dynamics {
            hits.extend(CollisionWorld::dynamic_queries(bodies).raycast_all(
                origin,
                direction,
                distance,
                include_triggers,
                exclude,
            )?);
        }
        hits.extend(
            self.terrain
                .raycast_all(origin, direction, distance, exclude)?,
        );
        hits.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.object.cmp(&b.object))
        });
        let mut seen = std::collections::HashSet::new();
        hits.retain(|hit| seen.insert(hit.object));
        Ok(hits)
    }

    /// Events are ordered by simulation tick, then by trigger and object ID.
    pub fn drain_trigger_events(&mut self) -> Vec<TriggerEvent> {
        std::mem::take(&mut self.trigger_events)
    }

    /// Compile and start a graph before replacing the active graph.
    pub fn attach_graph(&mut self, graph: &Graph) -> Result<(), String> {
        self.attach_graph_inner(graph, None)
    }

    fn attach_graph_inner(
        &mut self,
        graph: &Graph,
        known_objects: Option<&HashSet<u64>>,
    ) -> Result<(), String> {
        let definition = graph.encode()?;
        let program = graph.compile()?;
        if let Some(objects) = known_objects {
            graph.validate_object_ids(objects)?;
        } else {
            graph.validate_scene_objects(&self.scene)?;
        }
        for node in &graph.nodes {
            if let crate::NodeKind::SetLocale(id) = node.kind {
                self.localization
                    .as_ref()
                    .ok_or("Graph requires a localization catalog")?
                    .locale_for_id(id)?;
            }
            if node.kind == crate::NodeKind::PlaySceneCinematic && self.scene_cinematic.is_none() {
                return Err("Graph requires a scene cinematic".into());
            }
            if let crate::NodeKind::SetUiVisible(id) = node.kind {
                if !self.ui.as_ref().is_some_and(|ui| ui.has_node(id)) {
                    return Err(format!("Graph references missing UI node {id}"));
                }
            }
            if let crate::NodeKind::UiClick(id) = node.kind {
                if !self.ui.as_ref().is_some_and(|ui| ui.has_button(id)) {
                    return Err(format!("Graph references missing UI button {id}"));
                }
            }
        }
        let mut state = GraphState::default();
        let signals = program.run(GraphEvent::Start, &mut state)?;
        let play_cinematic = state.take_cinematic_request();
        let locale = match state.take_locale_request() {
            Some(id) => Some(
                self.localization
                    .as_ref()
                    .unwrap()
                    .locale_for_id(id)?
                    .to_owned(),
            ),
            None => self.locale.clone(),
        };
        let mut ui = self
            .scene
            .visual_ui
            .as_deref()
            .map(crate::UiDocument::decode)
            .transpose()?
            .map(|document| document.tree())
            .transpose()?;
        if let (Some(ui), Some(catalog), Some(locale)) = (&mut ui, &self.localization, &locale) {
            ui.localize(catalog, locale)?;
        }
        self.ui = ui;
        self.locale = locale;
        if let Some(intensity) = state.sun_intensity() {
            self.scene.lighting.intensity = intensity;
        }
        self.graph = Some((program, state));
        self.graph_definition = Some(definition);
        self.graph_signals = signals;
        self.pending_ui_clicks.clear();
        self.apply_ui_visibility();
        if play_cinematic {
            self.start_scene_cinematic(false)?;
        }
        Ok(())
    }

    fn apply_ui_visibility(&mut self) {
        if let (Some((_, state)), Some(ui)) = (&self.graph, &mut self.ui) {
            for (&id, &visible) in state.ui_visibility() {
                ui.set_visible(id, visible);
            }
        }
    }

    /// Visibility affects rendering only. Colliders remain active.
    pub fn object_visible(&self, id: u64) -> bool {
        self.graph_state()
            .is_none_or(|state| state.object_visible(id))
    }

    pub fn graph_state(&self) -> Option<&GraphState> {
        self.graph.as_ref().map(|(_, state)| state)
    }

    /// Preview an event against the current graph snapshot. This does not
    /// dispatch signals, change the scene or advance the live session.
    pub fn debug_graph_event(
        &self,
        event: GraphEvent,
    ) -> Result<crate::GraphDebugSession<'_>, String> {
        let (program, state) = self.graph.as_ref().ok_or("No graph is attached")?;
        program.debug_session(event, state)
    }

    /// Drain targeted audio interactions after advancing the session.
    pub fn drain_audio_interactions(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.audio_interactions)
    }

    fn audio_interaction(&self, pressed: bool, feet: [f32; 3]) -> Result<Option<u64>, String> {
        if !pressed || self.scene.audio_emitters.is_empty() {
            return Ok(None);
        }
        Ok(self.audio_for_target(self.interaction_target(feet)?))
    }

    fn audio_for_target(&self, target: Option<u64>) -> Option<u64> {
        target.filter(|id| {
            self.object_visible(*id)
                && self
                    .scene
                    .audio_emitters
                    .iter()
                    .any(|e| e.object == *id && e.start == gana_core::AudioStart::Interact)
        })
    }

    pub fn drain_graph_signals(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.graph_signals)
    }

    fn tick_graph(
        &self,
        state: &mut Option<GraphState>,
        signals: &mut Vec<u32>,
        interaction: (bool, [f32; 3]),
        ui_clicks: &[u64],
        cinematic_markers: &[u64],
        world_interactions: &[Option<u64>],
    ) -> Result<(), String> {
        if let (Some((program, _)), Some(state)) = (&self.graph, state) {
            let mut emitted = program.run(GraphEvent::Tick, state)?;
            for &id in cinematic_markers {
                emitted.extend(program.run(GraphEvent::CinematicMarker(id), state)?);
            }
            for &id in ui_clicks {
                emitted.extend(program.run(GraphEvent::UiClick(id), state)?);
            }
            if interaction.0 {
                emitted.extend(program.run(GraphEvent::Interact, state)?);
                if let Some(target) = self.interaction_target(interaction.1)? {
                    if state.object_visible(target) {
                        emitted.extend(program.run(GraphEvent::InteractObject(target), state)?);
                    }
                }
            }
            for &target in world_interactions {
                emitted.extend(program.run(GraphEvent::Interact, state)?);
                if let Some(id) = target {
                    if state.object_visible(id) {
                        emitted.extend(program.run(GraphEvent::InteractObject(id), state)?);
                    }
                }
                if signals.len() + emitted.len() > MAX_PENDING_TRIGGERS {
                    return Err(
                        "Too many pending graph signals; drain signals before advancing".into(),
                    );
                }
            }
            if signals.len() + emitted.len() > MAX_PENDING_TRIGGERS {
                return Err(
                    "Too many pending graph signals; drain signals before advancing".into(),
                );
            }
            signals.extend(emitted);
        }
        Ok(())
    }

    fn collect_triggers(
        world: &CollisionWorld,
        dynamic: Option<&CollisionWorld>,
        character: &Character,
        path: &[crate::dynamics::MotionSegment],
        bodies: Option<(&crate::dynamics::BodyPaths, &BoxDynamics)>,
        overlaps: &mut HashSet<(u64, u64)>,
        events: &mut Vec<TriggerEvent>,
    ) -> Result<(), String> {
        let config = character.config;
        let center = [
            character.position[0],
            character.position[1] + config.height * 0.5,
            character.position[2],
        ];
        let mut next = world.trigger_overlaps_box(
            center,
            [config.radius, config.height * 0.5, config.radius],
            PLAYER_TRIGGER_ID,
        )?;
        if let Some(dynamic) = dynamic {
            next.extend(world.dynamic_trigger_overlaps(dynamic)?);
        }
        if next.len() > MAX_PENDING_TRIGGERS {
            return Err("Too many trigger overlaps".into());
        }
        let mut changes: Vec<_> = next
            .difference(overlaps)
            .map(|&(trigger, other)| TriggerEvent {
                trigger,
                other,
                entered: true,
            })
            .chain(
                overlaps
                    .difference(&next)
                    .map(|&(trigger, other)| TriggerEvent {
                        trigger,
                        other,
                        entered: false,
                    }),
            )
            .collect();
        Self::append_trigger_crossings(
            world,
            PLAYER_TRIGGER_ID,
            [config.radius, config.height * 0.5, config.radius],
            path,
            overlaps,
            &next,
            &mut changes,
        )?;
        if let Some((paths, dynamics)) = bodies {
            for (&id, path) in paths {
                if let Some(body) = dynamics.body(id) {
                    Self::append_trigger_crossings(
                        world,
                        id,
                        body.half_extents,
                        path,
                        overlaps,
                        &next,
                        &mut changes,
                    )?;
                }
            }
        }
        if events.len() + changes.len() > MAX_PENDING_TRIGGERS {
            return Err("Too many pending trigger events; drain events before advancing".into());
        }
        changes.sort_by_key(|e| (e.trigger, e.other));
        events.extend(changes);
        *overlaps = next;
        Ok(())
    }

    // Merge adjacent path intervals before emitting crossings missed by endpoint sampling.
    #[allow(clippy::too_many_arguments)]
    fn append_trigger_crossings(
        world: &CollisionWorld,
        other: u64,
        half: [f32; 3],
        path: &[crate::dynamics::MotionSegment],
        previous: &HashSet<(u64, u64)>,
        next: &HashSet<(u64, u64)>,
        changes: &mut Vec<TriggerEvent>,
    ) -> Result<(), String> {
        let mut crossings = std::collections::BTreeMap::<u64, Vec<(f32, f32)>>::new();
        let mut candidates = 0usize;
        for (index, &(start, end)) in path.iter().enumerate() {
            let displacement = std::array::from_fn(|i| end[i] - start[i]);
            for hit in world.sweep_triggers(start, half, displacement, None)? {
                candidates += 1;
                if candidates > MAX_PENDING_TRIGGERS {
                    return Err("Too many swept trigger intervals".into());
                }
                if hit.exit - hit.enter <= 1e-6 {
                    continue;
                }
                let interval = (index as f32 + hit.enter, index as f32 + hit.exit);
                let intervals = crossings.entry(hit.trigger).or_default();
                if let Some(last) = intervals.last_mut() {
                    if interval.0 <= last.1 + 1e-5 {
                        last.1 = last.1.max(interval.1);
                        continue;
                    }
                }
                intervals.push(interval);
            }
        }
        changes.retain(|event| event.other != other || !crossings.contains_key(&event.trigger));
        for (trigger, intervals) in crossings {
            let key = (trigger, other);
            let mut inside = previous.contains(&key);
            let mut emit = |entered| -> Result<(), String> {
                if changes.len() >= MAX_PENDING_TRIGGERS {
                    return Err("Too many trigger crossings".into());
                }
                changes.push(TriggerEvent {
                    trigger,
                    other,
                    entered,
                });
                Ok(())
            };
            for (start, end) in intervals {
                if start > 1e-5 && inside {
                    emit(false)?;
                    inside = false;
                }
                if !inside {
                    emit(true)?;
                    inside = true;
                }
                if end < path.len() as f32 - 1e-5 {
                    emit(false)?;
                    inside = false;
                }
            }
            if inside != next.contains(&key) {
                emit(!inside)?;
            }
        }
        Ok(())
    }

    /// Attach authored behaviors to this session. Actions are serviced through the mailbox.
    pub fn attach_scene_behaviors(
        &mut self,
        document: &crate::SceneBehaviorDocument,
        config: crate::SimulationLodConfig,
        mailbox_capacity: usize,
    ) -> Result<(), String> {
        if self.behaviors.is_some() {
            return Err("Scene behaviors already attached".into());
        }
        self.behaviors = Some(crate::SceneBehaviorRuntime::new(
            document,
            &self.scene,
            config,
            1. / 60.,
            mailbox_capacity,
        )?);
        Ok(())
    }

    /// Attach a validated bundle and its visual-script bindings together.
    pub fn attach_scene_behavior_bundle(
        &mut self,
        bundle: &crate::SceneBehaviorBundle,
        config: crate::SimulationLodConfig,
        mailbox_capacity: usize,
    ) -> Result<(), String> {
        if self.behaviors.is_some() {
            return Err("Scene behaviors already attached".into());
        }
        bundle.validate(&self.scene)?;
        let mut runtime = crate::SceneBehaviorRuntime::new(
            &bundle.behaviors,
            &self.scene,
            config,
            1. / 60.,
            mailbox_capacity,
        )?;
        runtime.apply_graph_document(&bundle.graph)?;
        if !bundle.timed_actions.durations().is_empty() {
            runtime.set_timed_actions(Some(bundle.timed_actions.clone()));
        }
        self.behaviors = Some(runtime);
        Ok(())
    }

    pub fn scene_behaviors(&self) -> Option<&crate::SceneBehaviorRuntime> {
        self.behaviors.as_ref()
    }

    pub fn scene_behaviors_mut(&mut self) -> Option<&mut crate::SceneBehaviorRuntime> {
        self.behaviors.as_mut()
    }

    /// Cancel running actions before returning the runtime and its pending events.
    pub fn detach_scene_behaviors(&mut self) -> Option<crate::SceneBehaviorRuntime> {
        let mut runtime = self.behaviors.take()?;
        runtime.shutdown();
        Some(runtime)
    }

    fn tick_scene_behaviors(
        &self,
        behaviors: &mut Option<crate::SceneBehaviorRuntime>,
        dynamics: Option<&BoxDynamics>,
        position: [f32; 3],
        graph: Option<&GraphState>,
    ) -> Result<(), String> {
        let Some(runtime) = behaviors else {
            return Ok(());
        };
        // Dynamic bodies are staged until the entire advance succeeds.
        let mut scene = Cow::Borrowed(&self.scene);
        if let Some(dynamics) = dynamics.filter(|_| !self.body_objects.is_empty()) {
            let scene = scene.to_mut();
            for &(index, id) in &self.body_objects {
                if let Some(body) = dynamics.body(id) {
                    scene.objects[index].transform.position = body.position;
                }
            }
        }
        runtime.tick(
            &scene,
            [f64::from(position[0]), f64::from(position[2])],
            graph,
        )?;
        Ok(())
    }

    fn apply_bodies(&mut self) {
        if let Some(dynamics) = &self.dynamics {
            for &(index, id) in &self.body_objects {
                if let Some(body) = dynamics.body(id) {
                    self.scene.objects[index].transform.position = body.position;
                }
            }
        }
    }

    fn step_character(
        &self,
        character: &mut Character,
        dynamic: Option<&CollisionWorld>,
        input: crate::InputFrame,
        dt: f32,
    ) -> Result<Vec<crate::dynamics::MotionSegment>, String> {
        if !self
            .colliders
            .as_ref()
            .is_some_and(CollisionWorld::has_triggers)
        {
            character.step_cached(
                &self.scene,
                crate::character::CharacterQueries {
                    colliders: self.colliders.as_ref(),
                    dynamic,
                    players: None,
                    terrain: Some(&self.terrain),
                    meshes: Some(&self.mesh_collision),
                },
                input,
                dt,
            )?;
            Ok(Vec::new())
        } else {
            character.step_cached_traced(
                &self.scene,
                crate::character::CharacterQueries {
                    colliders: self.colliders.as_ref(),
                    dynamic,
                    players: None,
                    terrain: Some(&self.terrain),
                    meshes: Some(&self.mesh_collision),
                },
                input,
                dt,
            )
        }
    }

    pub(crate) fn step_character_root_motion(
        &self,
        character: &mut Character,
        motion: crate::RootMotion,
        facing: gana_core::Rotation,
        jump_pressed: bool,
        dt: f32,
    ) -> Result<(), String> {
        let dynamic = self.world_dynamic_queries();
        character.step_cached_root_motion(
            &self.scene,
            crate::character::CharacterQueries {
                colliders: self.colliders.as_ref(),
                dynamic: dynamic.as_ref(),
                players: None,
                terrain: Some(&self.terrain),
                meshes: Some(&self.mesh_collision),
            },
            motion,
            facing,
            jump_pressed,
            dt,
        )
    }

    pub(crate) fn step_world_character(
        &self,
        character: &mut crate::Character,
        input: crate::InputFrame,
        dynamic: Option<&CollisionWorld>,
        players: Option<(&CollisionWorld, u64)>,
    ) -> Result<(), String> {
        character.step_cached(
            &self.scene,
            crate::character::CharacterQueries {
                colliders: self.colliders.as_ref(),
                dynamic,
                players,
                terrain: Some(&self.terrain),
                meshes: Some(&self.mesh_collision),
            },
            input,
            1. / 60.,
        )
    }

    pub(crate) fn world_dynamic_queries(&self) -> Option<CollisionWorld> {
        self.dynamics.as_ref().map(CollisionWorld::dynamic_queries)
    }

    fn step_dynamics(
        &self,
        dynamics: &mut BoxDynamics,
        dt: f32,
        water_seconds: f64,
    ) -> Result<crate::dynamics::BodyPaths, String> {
        let world = self
            .colliders
            .as_ref()
            .ok_or("Missing static collision world")?;
        if !dynamics.has_buoyancy() {
            if world.has_triggers() {
                return dynamics.step_with_scene_traced(
                    world,
                    &self.terrain,
                    &self.mesh_collision,
                    dt,
                    None,
                );
            }
            dynamics.step_with_scene(world, &self.terrain, &self.mesh_collision, dt, None)?;
            return Ok(Default::default());
        }
        // Dynamic water is a leaf root. Sample its position at the start of this tick.
        let live_index = if self.water_index.is_none() {
            let mut scene = self.scene.clone();
            for &(index, id) in &self.body_objects {
                if let Some(body) = dynamics.body(id) {
                    scene.objects[index].transform.position = body.position;
                }
            }
            Some(gana_core::WaterSurfaceIndex::new(&scene)?)
        } else {
            None
        };
        let index = self
            .water_index
            .as_ref()
            .or(live_index.as_ref())
            .ok_or("Missing water index")?;
        let sample =
            |bottom, top| index.submerged_fraction(bottom, top, water_seconds, &self.water_waves);
        if world.has_triggers() {
            dynamics.step_with_scene_traced(
                world,
                &self.terrain,
                &self.mesh_collision,
                dt,
                Some(&sample),
            )
        } else {
            dynamics.step_with_scene(
                world,
                &self.terrain,
                &self.mesh_collision,
                dt,
                Some(&sample),
            )?;
            Ok(Default::default())
        }
    }

    pub fn input(&mut self) -> &mut InputMap {
        &mut self.input
    }
    pub fn character(&self) -> &Character {
        &self.character
    }

    /// Set horizontal controller speed in world units per second.
    pub fn set_character_speed(&mut self, speed: f32) -> Result<(), String> {
        if !speed.is_finite() || !(0. ..=1000.).contains(&speed) {
            return Err("Character speed must be finite and between 0 and 1000".into());
        }
        self.character.config.speed = speed;
        Ok(())
    }
    /// Start the timeline embedded in the scene. It never starts implicitly.
    pub fn start_scene_cinematic(&mut self, looping: bool) -> Result<(), String> {
        let timeline = self
            .scene_cinematic
            .clone()
            .ok_or("Scene has no cinematic timeline")?;
        let mut player = crate::TimelinePlayer::default();
        player.playing = true;
        player.looping = looping;
        self.cinematic = Some(SessionCinematic {
            timeline,
            player,
            events: Vec::new(),
        });
        Ok(())
    }

    /// Start a cinematic camera override. It holds its final pose until stopped.
    pub fn start_cinematic(&mut self, timeline: crate::CinematicTimeline, looping: bool) {
        let mut player = crate::TimelinePlayer::default();
        player.playing = true;
        player.looping = looping;
        self.cinematic = Some(SessionCinematic {
            timeline: Arc::new(timeline),
            player,
            events: Vec::new(),
        });
    }

    pub fn stop_cinematic(&mut self) {
        self.cinematic = None;
    }

    pub fn set_cinematic_playing(&mut self, playing: bool) -> Result<(), String> {
        let cinematic = self.cinematic.as_mut().ok_or("No cinematic is active")?;
        cinematic.player.playing = playing;
        Ok(())
    }

    pub fn seek_cinematic(&mut self, time: f64) -> Result<(), String> {
        let cinematic = self.cinematic.as_mut().ok_or("No cinematic is active")?;
        cinematic.player.seek(time, &cinematic.timeline)
    }

    /// Full pose including roll and vertical field of view.
    pub fn cinematic_pose(&self) -> Result<Option<crate::CinematicPose>, String> {
        self.cinematic
            .as_ref()
            .map(|c| c.timeline.sample(c.player.time()))
            .transpose()
    }

    pub fn drain_cinematic_events(&mut self) -> Vec<crate::TimelineEvent> {
        self.cinematic
            .as_mut()
            .map_or_else(Vec::new, |c| std::mem::take(&mut c.events))
    }

    fn plan_requested_cinematic(&self, elapsed: f64) -> Result<SessionCinematic, String> {
        let timeline = self
            .scene_cinematic
            .clone()
            .ok_or("Scene has no cinematic timeline")?;
        let mut player = crate::TimelinePlayer::default();
        player.playing = true;
        let events = player.advance(elapsed, &timeline)?;
        Ok(SessionCinematic {
            timeline,
            player,
            events,
        })
    }

    fn advance_cinematic(
        cinematic: &mut Option<SessionCinematic>,
        seconds: f64,
    ) -> Result<Vec<u64>, String> {
        let Some(cinematic) = cinematic else {
            return Ok(Vec::new());
        };
        let events = cinematic.player.advance(seconds, &cinematic.timeline)?;
        if cinematic.events.len() + events.len() > MAX_PENDING_TRIGGERS {
            return Err("Too many pending cinematic events".into());
        }
        let ids = events
            .iter()
            .map(|event| crate::cinematic_marker_id(&event.name))
            .collect();
        cinematic.events.extend(events);
        Ok(ids)
    }

    /// Resolve the active render camera. Cinematics retain their authored
    /// roll and lens; the rig uses the caller's default lens when no cut is active.
    pub fn render_camera(
        &self,
        rig: &crate::CameraRig,
        yaw: f32,
        pitch: f32,
        default_vertical_fov: f32,
        viewport: [u32; 2],
        clip: [f32; 2],
    ) -> Result<crate::RenderCamera, String> {
        if let Some(pose) = self.cinematic_pose()? {
            return crate::RenderCamera::from_cinematic_pose(pose, viewport, clip);
        }
        let pose = self.camera_pose(rig, yaw, pitch)?;
        crate::RenderCamera::from_pose(pose, default_vertical_fov, viewport, clip)
    }

    /// Resolve a render camera with third-person return smoothing. Failed
    /// camera or lens validation leaves the caller's smoothing history intact.
    pub fn render_camera_smoothed(
        &self,
        rig: &crate::CameraRig,
        orientation: [f32; 2],
        lens: crate::CameraLens,
        elapsed: f32,
        smoothing: &mut crate::CameraFollowSmoothing,
    ) -> Result<crate::RenderCamera, String> {
        let [yaw, pitch] = orientation;
        let mut next = smoothing.clone();
        let pose = self.camera_pose_smoothed(rig, yaw, pitch, elapsed, &mut next)?;
        let camera = if let Some(cinematic) = self.cinematic_pose()? {
            crate::RenderCamera::from_cinematic_pose(cinematic, lens.viewport, lens.clip)?
        } else {
            crate::RenderCamera::from_pose(pose, lens.vertical_fov, lens.viewport, lens.clip)?
        };
        *smoothing = next;
        Ok(camera)
    }

    pub fn camera_pose(
        &self,
        rig: &crate::CameraRig,
        yaw: f32,
        pitch: f32,
    ) -> Result<crate::CameraPose, String> {
        if let Some(pose) = self.cinematic_pose()? {
            return Ok(crate::CameraPose {
                position: pose.position,
                forward: pose.rotation.rotate_vector([0., 0., 1.]),
            });
        }
        let dynamic = if rig.mode == crate::CameraMode::ThirdPerson {
            self.dynamics.as_ref().map(CollisionWorld::dynamic_queries)
        } else {
            None
        };
        let mut pose = rig.pose_cached(
            &self.scene,
            &self.terrain,
            [self.colliders.as_ref(), dynamic.as_ref()],
            self.render_position(),
            yaw,
            pitch,
        )?;
        if rig.mode == crate::CameraMode::ThirdPerson {
            let feet = self.render_position();
            let eye = [feet[0], feet[1] + rig.eye_height, feet[2]];
            let back = pose.forward.map(|v| -v);
            let distance = (0..3)
                .map(|i| (pose.position[i] - eye[i]) * back[i])
                .sum::<f32>()
                .max(0.);
            let obstruction = if rig.collision_padding >= 0.001 {
                self.mesh_collision
                    .cast_sphere(eye, rig.collision_padding, back, distance, None)?
                    .map(|hit| hit.distance)
            } else {
                self.mesh_collision
                    .raycast(eye, back, distance, None)?
                    .map(|hit| hit.distance)
            };
            if let Some(distance) = obstruction {
                pose.position = std::array::from_fn(|i| eye[i] + back[i] * distance);
            }
        }
        Ok(pose)
    }

    /// Resolve obstruction first, then smooth only the third-person return distance.
    /// Cinematic and authored camera cuts reset the follow history.
    pub fn camera_pose_smoothed(
        &self,
        rig: &crate::CameraRig,
        yaw: f32,
        pitch: f32,
        elapsed: f32,
        smoothing: &mut crate::CameraFollowSmoothing,
    ) -> Result<crate::CameraPose, String> {
        if !(0. ..=1.).contains(&elapsed) {
            return Err("Invalid camera smoothing time".into());
        }
        let pose = self.camera_pose(rig, yaw, pitch)?;
        if self.cinematic_pose()?.is_some() {
            smoothing.reset();
            return Ok(pose);
        }
        smoothing.apply(rig, self.render_position(), pose, elapsed)
    }

    /// Return the optional authored camera without changing the player rig.
    pub fn scene_camera_pose(&self) -> Result<Option<crate::CameraPose>, String> {
        self.scene
            .scene_camera
            .map(crate::CameraPose::from_scene_camera)
            .transpose()
    }
    pub fn interaction_prompt(&self) -> Result<bool, String> {
        if !self.scene.player_hud.interaction_prompt {
            return Ok(false);
        }
        Ok(self
            .interaction_target(self.render_position())?
            .is_some_and(|id| {
                self.object_visible(id)
                    && (self
                        .graph
                        .as_ref()
                        .is_some_and(|(program, _)| program.handles_object_interaction(id))
                        || self
                            .scene
                            .audio_emitters
                            .iter()
                            .any(|e| e.object == id && e.start == gana_core::AudioStart::Interact))
            }))
    }

    /// The closest collider within reach along the first-person view.
    pub fn interaction_target(&self, feet: [f32; 3]) -> Result<Option<u64>, String> {
        let Some(yaw) = self.view_yaw else {
            return Ok(None);
        };
        self.interaction_target_direction(feet, yaw, self.view_pitch)
    }

    pub(crate) fn interaction_target_direction(
        &self,
        feet: [f32; 3],
        yaw: f32,
        pitch: f32,
    ) -> Result<Option<u64>, String> {
        if !yaw.is_finite() || !pitch.is_finite() || pitch.abs() > std::f32::consts::FRAC_PI_2 {
            return Err("Invalid interaction direction".into());
        }
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let direction = [sy * cp, sp, cy * cp];
        let mut origin = feet;
        origin[1] += crate::CameraRig::default().eye_height;
        let reach = 3.;
        let Some(hit) = self.raycast_colliders(origin, direction, reach, false, None)? else {
            return Ok(None);
        };
        if self
            .terrain
            .ray_distance(origin, direction, hit.distance)
            .is_some()
        {
            return Ok(None);
        }
        Ok(Some(hit.object))
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Rotate action movement into the camera's horizontal basis.
    pub fn set_view_yaw(&mut self, yaw: f32) -> Result<(), String> {
        if !yaw.is_finite() {
            return Err("Invalid view yaw".into());
        }
        self.view_yaw = Some(yaw);
        Ok(())
    }

    pub fn set_view_direction(&mut self, yaw: f32, pitch: f32) -> Result<(), String> {
        if !pitch.is_finite() || pitch.abs() > std::f32::consts::FRAC_PI_2 {
            return Err("Invalid view pitch".into());
        }
        self.set_view_yaw(yaw)?;
        self.view_pitch = pitch;
        Ok(())
    }

    /// Current authored input view, including a restored checkpoint direction.
    pub fn view_direction(&self) -> (Option<f32>, f32) {
        (self.view_yaw, self.view_pitch)
    }

    fn input_frame(input: &mut InputMap, yaw: Option<f32>) -> crate::InputFrame {
        let mut frame = input.tick();
        if let Some(yaw) = yaw {
            let (s, c) = yaw.sin_cos();
            let [x, z] = frame.movement;
            frame.movement = [-c * x - s * z, s * x - c * z];
        }
        frame
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused != paused {
            self.paused = paused;
            if paused {
                self.ui_input(crate::UiInput::CancelPointer);
            }
            self.clock.reset();
            self.input.clear();
            self.previous = self.character.position;
            self.alpha = 1.;
        }
    }

    pub fn render_position(&self) -> [f32; 3] {
        std::array::from_fn(|i| {
            self.previous[i] + (self.character.position[i] - self.previous[i]) * self.alpha
        })
    }

    pub fn advance(&mut self, elapsed: f64) -> Result<StepPlan, String> {
        self.advance_inner(elapsed, None, &[])
    }

    /// Advance one server-owned fixed tick using validated world-space input.
    pub fn advance_network_tick(&mut self, frame: crate::InputFrame) -> Result<StepPlan, String> {
        let [x, z] = frame.movement;
        if self.paused || !x.is_finite() || !z.is_finite() || x.hypot(z) > 1.0001 {
            return Err("Invalid network tick or paused session".into());
        }
        self.advance_inner(1. / 60., Some(frame), &[])
    }

    pub(crate) fn advance_world_tick(
        &mut self,
        interactions: &[Option<u64>],
    ) -> Result<StepPlan, String> {
        if self.paused || interactions.len() > 1024 {
            return Err("Invalid shared world tick".into());
        }
        self.advance_inner(1. / 60., Some(crate::InputFrame::default()), interactions)
    }

    fn advance_inner(
        &mut self,
        elapsed: f64,
        network: Option<crate::InputFrame>,
        world_interactions: &[Option<u64>],
    ) -> Result<StepPlan, String> {
        if self.paused {
            return Ok(StepPlan {
                steps: 0,
                step_seconds: 1. / 60.,
                alpha: 1.,
                dropped_seconds: 0.,
            });
        }
        let mut clock = self.clock.clone();
        let plan = clock.advance(elapsed)?;
        let mut cinematic = self.cinematic.clone();
        let water_ticks = self
            .water_ticks
            .checked_add(u64::from(plan.steps))
            .ok_or("Water tick overflow")?;
        let mut character = self.character.clone();
        let mut input = self.input.clone();
        let mut dynamics = self.dynamics.clone();
        let mut overlaps = self.trigger_overlaps.clone();
        let mut events = self.trigger_events.clone();
        let mut graph_state = self.graph_state().cloned();
        let mut graph_signals = self.graph_signals.clone();
        let ui_clicks: Vec<_> = self.pending_ui_clicks.iter().copied().collect();
        let mut audio_interactions = self.audio_interactions.clone();
        let mut behaviors = if plan.steps > 0 {
            self.behaviors.clone()
        } else {
            None
        };
        let mut previous = self.previous;
        for step in 0..plan.steps {
            let cinematic_markers = Self::advance_cinematic(&mut cinematic, plan.step_seconds)?;
            let frame = network.unwrap_or_else(|| Self::input_frame(&mut input, self.view_yaw));
            if let Some(id) = self.audio_interaction(frame.interact_pressed, character.position)? {
                if audio_interactions.len() >= MAX_PENDING_TRIGGERS {
                    return Err("Too many pending audio interactions".into());
                }
                audio_interactions.push(id);
            }
            if step == 0 {
                for &target in world_interactions {
                    if let Some(id) = self.audio_for_target(target) {
                        if audio_interactions.len() >= MAX_PENDING_TRIGGERS {
                            return Err("Too many pending audio interactions".into());
                        }
                        audio_interactions.push(id);
                    }
                }
            }
            self.tick_graph(
                &mut graph_state,
                &mut graph_signals,
                (frame.interact_pressed, character.position),
                if step == 0 { &ui_clicks } else { &[] },
                &cinematic_markers,
                if step == 0 { world_interactions } else { &[] },
            )?;
            if graph_state
                .as_mut()
                .is_some_and(GraphState::take_cinematic_request)
            {
                cinematic = Some(self.plan_requested_cinematic(0.)?);
            }
            let body_paths = if let Some(bodies) = &mut dynamics {
                self.step_dynamics(
                    bodies,
                    plan.step_seconds as f32,
                    self.water_seconds() + f64::from(step) * plan.step_seconds,
                )?
            } else {
                Default::default()
            };
            previous = character.position;
            let dynamic = dynamics.as_ref().map(CollisionWorld::dynamic_queries);
            let path = self.step_character(
                &mut character,
                dynamic.as_ref(),
                frame,
                plan.step_seconds as f32,
            )?;
            if let Some(world) = &self.colliders {
                Self::collect_triggers(
                    world,
                    dynamic.as_ref(),
                    &character,
                    &path,
                    dynamics.as_ref().map(|d| (&body_paths, d)),
                    &mut overlaps,
                    &mut events,
                )?;
            }
            self.tick_scene_behaviors(
                &mut behaviors,
                dynamics.as_ref(),
                character.position,
                graph_state.as_ref(),
            )?;
        }
        if let Some(id) = graph_state
            .as_mut()
            .and_then(GraphState::take_locale_request)
        {
            let locale = self
                .localization
                .as_ref()
                .ok_or("Missing localization catalog")?
                .locale_for_id(id)?
                .to_owned();
            self.set_locale(&locale)?;
        }
        if plan.steps > 0 {
            self.behaviors = behaviors;
        }
        self.clock = clock;
        self.cinematic = cinematic;
        self.water_ticks = water_ticks;
        self.character = character;
        self.input = input;
        self.dynamics = dynamics;
        self.trigger_overlaps = overlaps;
        self.trigger_events = events;
        if let Some(intensity) = graph_state.as_ref().and_then(GraphState::sun_intensity) {
            self.scene.lighting.intensity = intensity;
        }
        if let (Some((_, state)), Some(next)) = (&mut self.graph, graph_state) {
            *state = next;
        }
        self.graph_signals = graph_signals;
        self.apply_ui_visibility();
        if plan.steps > 0 {
            self.pending_ui_clicks.clear();
        }
        self.audio_interactions = audio_interactions;
        self.apply_bodies();
        self.previous = previous;
        self.alpha = plan.alpha as f32;
        Ok(plan)
    }

    pub fn step_once(&mut self) -> Result<(), String> {
        if !self.paused {
            return Err("Pause the session before stepping".into());
        }
        let mut cinematic = self.cinematic.clone();
        let cinematic_markers = Self::advance_cinematic(&mut cinematic, 1. / 60.)?;
        let water_ticks = self
            .water_ticks
            .checked_add(1)
            .ok_or("Water tick overflow")?;
        let mut character = self.character.clone();
        let mut input = self.input.clone();
        let mut dynamics = self.dynamics.clone();
        let mut overlaps = self.trigger_overlaps.clone();
        let mut events = self.trigger_events.clone();
        let mut graph_state = self.graph_state().cloned();
        let mut graph_signals = self.graph_signals.clone();
        let frame = Self::input_frame(&mut input, self.view_yaw);
        let mut audio_interactions = self.audio_interactions.clone();
        if let Some(id) = self.audio_interaction(frame.interact_pressed, character.position)? {
            if audio_interactions.len() >= MAX_PENDING_TRIGGERS {
                return Err("Too many pending audio interactions".into());
            }
            audio_interactions.push(id);
        }
        let ui_clicks: Vec<_> = self.pending_ui_clicks.iter().copied().collect();
        self.tick_graph(
            &mut graph_state,
            &mut graph_signals,
            (frame.interact_pressed, character.position),
            &ui_clicks,
            &cinematic_markers,
            &[],
        )?;
        let body_paths = if let Some(bodies) = &mut dynamics {
            self.step_dynamics(bodies, 1. / 60., self.water_seconds())?
        } else {
            Default::default()
        };
        let dynamic = dynamics.as_ref().map(CollisionWorld::dynamic_queries);
        let path = self.step_character(&mut character, dynamic.as_ref(), frame, 1. / 60.)?;
        if let Some(world) = &self.colliders {
            Self::collect_triggers(
                world,
                dynamic.as_ref(),
                &character,
                &path,
                dynamics.as_ref().map(|d| (&body_paths, d)),
                &mut overlaps,
                &mut events,
            )?;
        }
        let mut behaviors = self.behaviors.clone();
        self.tick_scene_behaviors(
            &mut behaviors,
            dynamics.as_ref(),
            character.position,
            graph_state.as_ref(),
        )?;
        if graph_state
            .as_mut()
            .is_some_and(GraphState::take_cinematic_request)
        {
            cinematic = Some(self.plan_requested_cinematic(0.)?);
        }
        if let Some(id) = graph_state
            .as_mut()
            .and_then(GraphState::take_locale_request)
        {
            let locale = self
                .localization
                .as_ref()
                .ok_or("Missing localization catalog")?
                .locale_for_id(id)?
                .to_owned();
            self.set_locale(&locale)?;
        }
        self.behaviors = behaviors;
        self.previous = self.character.position;
        self.character = character;
        self.input = input;
        self.dynamics = dynamics;
        self.trigger_overlaps = overlaps;
        self.trigger_events = events;
        if let Some(intensity) = graph_state.as_ref().and_then(GraphState::sun_intensity) {
            self.scene.lighting.intensity = intensity;
        }
        if let (Some((_, state)), Some(next)) = (&mut self.graph, graph_state) {
            *state = next;
        }
        self.graph_signals = graph_signals;
        self.apply_ui_visibility();
        self.pending_ui_clicks.clear();
        self.audio_interactions = audio_interactions;
        self.apply_bodies();
        self.water_ticks = water_ticks;
        self.cinematic = cinematic;
        self.alpha = 1.;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn streamed_physics_scene() -> Scene {
        use gana_core::{BoxBody, BoxCollider, BoxDistanceLimit, SceneObject, Transform};
        let mut scene = Scene::default();
        for (id, x) in [(1, 2.), (2, 5.)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Body {id}"),
                transform: Transform {
                    position: [x, 10., 2.],
                    ..Default::default()
                },
            });
            scene.box_colliders.push(BoxCollider {
                object: id,
                half_extents: [0.5; 3],
                trigger: false,
                body: Some(BoxBody::default()),
            });
        }
        scene.box_distance_limits.push(BoxDistanceLimit {
            a: 1,
            b: 2,
            min_distance: 2.,
            max_distance: 4.,
        });
        scene
    }

    #[test]
    fn streamed_rebase_preserves_global_ownership_and_suspended_bodies() {
        use crate::localize_streamed_scene;
        use gana_core::{CellCoord, WorldOrigin, WorldSceneCells};
        let mut scene = streamed_physics_scene();
        scene.objects[0].transform.position[0] = 99.5;
        scene.objects[1].transform.position[0] = 98.;
        scene.scene_camera = Some(gana_core::SceneCamera {
            position: [0.1, 4., 0.2],
            yaw: 0.,
            pitch: 0.,
        });
        scene.reflection_probe = Some(gana_core::SceneReflectionProbe {
            center: [32., 4., 12.],
            ..Default::default()
        });
        let catalog = WorldSceneCells::split(&scene, 100.)
            .unwrap()
            .catalog()
            .unwrap();
        let source = CellCoord { x: 0, z: 0 };
        let mut play =
            PlaySession::new_streamed_with_colliders(&scene, [0., 20., 0.], &[1, 2].into())
                .unwrap();
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        play.set_box_velocity(1, [60., 0., 0.]).unwrap();
        play.advance(1. / 60.).unwrap();
        play.register_streamed_body_migration(1, source, &catalog)
            .unwrap();
        let before = play.streamed_body_migrations().unwrap()[0].position;
        play.replace_streamed_static_scene(&Scene {
            scene_camera: scene.scene_camera,
            reflection_probe: scene.reflection_probe,
            ..Default::default()
        })
        .unwrap();
        let mut wrong = WorldOrigin::new(1024., 2048.).unwrap();
        assert!(play
            .rebase_streamed_origin_with_effects(&mut origin, [3072., 0., 0.], None, None, None)
            .unwrap()
            .is_some());
        assert!(play
            .rebase_streamed_origin_with_effects(&mut wrong, [4096., 0., 0.], None, None, None)
            .is_err());
        assert_eq!(
            play.scene.reflection_probe.unwrap().center,
            [-3040., 4., 12.]
        );
        let local = localize_streamed_scene(&scene, origin).unwrap();
        assert_eq!(local.reflection_probe, play.scene.reflection_probe);
        play.replace_streamed_static_scene(&local).unwrap();
        let migration = play.streamed_body_migrations().unwrap()[0];
        assert_eq!(migration.source, source);
        let world = play.streamed_world_position(migration.position).unwrap();
        assert!((world[0] - f64::from(before[0])).abs() < 0.001);
        assert_eq!(play.scene.scene_camera, local.scene_camera);
        play.rebase_streamed_origin_with_effects(&mut origin, [0.; 3], None, None, None)
            .unwrap();
        play.replace_streamed_static_scene(&localize_streamed_scene(&scene, origin).unwrap())
            .unwrap();
        assert_eq!(play.scene.scene_camera, scene.scene_camera);
        assert_eq!(play.scene.reflection_probe, scene.reflection_probe);
    }

    #[test]
    fn streamed_origin_checkpoint_restores_frame_and_rejects_unframed_saves() {
        use gana_core::{WorldOrigin, WorldSceneCells};
        let scene = streamed_physics_scene();
        let catalog = WorldSceneCells::split(&scene, 100.)
            .unwrap()
            .catalog()
            .unwrap();
        let root = std::env::temp_dir().join(format!("gana-stream-origin-{}", std::process::id()));
        let store = crate::SaveStore::new(root.clone(), 1).unwrap();
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        let mut play =
            PlaySession::new_streamed_with_colliders(&scene, [0., 20., 0.], &[1, 2].into())
                .unwrap();
        play.set_box_velocity(1, [2., 0., 0.]).unwrap();
        play.rebase_streamed_origin_with_effects(&mut origin, [3072., 0., 0.], None, None, None)
            .unwrap();
        let expected = play.box_state(1).unwrap();
        let changes = crate::WorldChanges::default();
        assert!(play
            .save_game_checkpoint(&store, "plain", 42, &changes, &catalog)
            .is_err());
        play.save_game_checkpoint_with_origin(&store, "framed", 42, &changes, &catalog, origin)
            .unwrap();
        let encoded = play
            .encode_origin_game_checkpoint(42, &changes, &catalog, origin)
            .unwrap();
        assert_eq!(store.load("framed").unwrap().1, encoded.as_bytes());
        let prepared = play
            .prepare_game_checkpoint(42, &changes, &catalog)
            .unwrap();
        let mut streamed = Vec::new();
        prepared.write_to(&mut streamed).unwrap();
        assert_eq!(prepared.len(), streamed.len() as u64);
        let mut fresh_origin = WorldOrigin::new(1024., 2048.).unwrap();
        let mut fresh =
            PlaySession::new_streamed_with_colliders(&scene, [0., 20., 0.], &[1, 2].into())
                .unwrap();
        fresh
            .load_game_checkpoint_with_origin(
                &store,
                "framed",
                42,
                crate::SaveRecovery::PrimaryOnly,
                &catalog,
                CheckpointFrame::new(&mut fresh_origin),
                |_, data| Ok(data.to_vec()),
            )
            .unwrap();
        assert_eq!(fresh_origin, origin);
        assert_eq!(fresh.box_state(1), Some(expected));
        fresh
            .replace_streamed_static_scene(&crate::localize_streamed_scene(&scene, origin).unwrap())
            .unwrap();
        assert_eq!(fresh.box_state(1), Some(expected));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn streamed_rebase_keeps_cinematic_source_and_playback_bound() {
        use crate::{CameraInterpolation, CameraKey, CameraSequence, CinematicTimeline};
        use gana_core::{Rotation, WorldOrigin};
        let timeline = CinematicTimeline::new(
            CameraSequence::new(
                vec![
                    CameraKey {
                        time: 0.,
                        position: [0.1, 5., 0.2],
                        rotation: Rotation::from_scaled_axis([0.2, 0.3, 0.4]).unwrap(),
                        vertical_fov: 60.,
                    },
                    CameraKey {
                        time: 2.,
                        position: [4096.25, 5., 0.2],
                        rotation: Rotation::default(),
                        vertical_fov: 60.,
                    },
                ],
                CameraInterpolation::Linear,
            )
            .unwrap(),
            vec![],
            2.,
        )
        .unwrap();
        let scene = Scene {
            cinematic_timeline: Some(timeline.encode().unwrap()),
            ..Default::default()
        };
        let mut play =
            PlaySession::new_streamed_with_colliders(&scene, [0., 5., 0.], &Default::default())
                .unwrap();
        play.start_scene_cinematic(false).unwrap();
        play.seek_cinematic(1.).unwrap();
        let before = play.cinematic_pose().unwrap().unwrap().position;
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        play.rebase_streamed_origin_with_effects(&mut origin, [4096., 0., 0.], None, None, None)
            .unwrap();
        let after = play.cinematic_pose().unwrap().unwrap().position;
        assert!((origin.to_world(after).unwrap()[0] - f64::from(before[0])).abs() < 0.001);
        play.replace_streamed_static_scene(
            &crate::localize_streamed_scene(&scene, origin).unwrap(),
        )
        .unwrap();
        play.rebase_streamed_origin_with_effects(&mut origin, [0.; 3], None, None, None)
            .unwrap();
        play.replace_streamed_static_scene(&scene).unwrap();
        assert!(play.cinematic_pose().unwrap().is_some());
    }

    #[test]
    fn streamed_rebase_requires_and_shifts_external_effects() {
        use gana_core::{SceneObject, WorldOrigin};
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Emitter".into(),
                transform: Default::default(),
            }],
            particle_emitters: vec![gana_core::SceneParticleEmitter {
                object: 1,
                seed: 0,
                autostart: true,
                settings: Default::default(),
            }],
            audio_clips: vec![gana_core::SceneAudioClip {
                id: 2,
                clip: gana_core::AudioClip::new(8_000, 1, vec![0.5; 64]).unwrap(),
            }],
            audio_emitters: vec![gana_core::AudioEmitter {
                object: 1,
                clip: 2,
                looping: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut play =
            PlaySession::new_streamed_with_colliders(&scene, [3., 3., 0.], &Default::default())
                .unwrap();
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        let mut particles = crate::SceneParticles::new(&scene).unwrap();
        particles.advance(&scene, 0.5).unwrap();
        let mut audio = crate::SceneAudio::new_streamed(&scene, 8_000).unwrap();
        let mut listener = crate::ListenerMotion::default();
        listener.sample([3., 3., 0.], 0.1);
        assert!(play
            .rebase_streamed_origin_with_effects(
                &mut origin,
                [3072., 0., 0.],
                None,
                Some(&mut audio),
                None
            )
            .is_err());
        assert_eq!(origin.position(), [0.; 3]);
        play.rebase_streamed_origin_with_effects(
            &mut origin,
            [3072., 0., 0.],
            Some(&mut particles),
            Some(&mut audio),
            Some(&mut listener),
        )
        .unwrap();
        particles.advance(play.scene(), 0.1).unwrap();
        audio.sync_resident(play.scene()).unwrap();
        assert_eq!(
            origin.to_world(play.character().position).unwrap(),
            [3., 3., 0.]
        );
    }

    #[test]
    fn streamed_bodies_keep_motion_constraints_and_settings_across_eviction() {
        let scene = streamed_physics_scene();
        let mut play =
            PlaySession::new_streamed_with_colliders(&scene, [0., 20., 0.], &[1, 2].into())
                .unwrap();
        play.set_box_velocity(1, [1., 2., 0.]).unwrap();
        play.set_body_buoyancy(1, Some(crate::Buoyancy::default()))
            .unwrap();
        play.set_box_solver_iterations(8).unwrap();
        play.advance(1. / 60.).unwrap();
        let before = play.dynamics.as_ref().unwrap().streamed_state(1).unwrap();
        play.replace_streamed_static_scene(&scene).unwrap();
        assert_eq!(play.dynamics.as_ref().unwrap().body(1), Some(&before.body));
        assert_eq!(
            play.scene.objects[0].transform.position,
            before.body.position
        );
        assert_eq!(play.distance_limit_diagnostics().len(), 1);
        play.replace_streamed_static_scene(&Scene::default())
            .unwrap();
        assert_eq!(play.streamed_bodies.as_ref().unwrap().len(), 2);
        assert!(play.dynamics.as_ref().unwrap().body(1).is_none());
        play.advance(0.1).unwrap();
        play.replace_streamed_static_scene(&scene).unwrap();
        let restored = play.dynamics.as_ref().unwrap().streamed_state(1).unwrap();
        assert_eq!(restored.body, before.body);
        assert_eq!(restored.buoyancy, before.buoyancy);
        assert_eq!(play.dynamics.as_ref().unwrap().solver_iterations(), 8);
        assert!(play.streamed_bodies.as_ref().unwrap().is_empty());
        assert_eq!(play.distance_limit_diagnostics().len(), 1);
    }

    #[test]
    fn streamed_physics_rejects_changed_topology_without_mutation() {
        let scene = streamed_physics_scene();
        let mut play =
            PlaySession::new_streamed_with_colliders(&scene, [0., 20., 0.], &[1, 2].into())
                .unwrap();
        play.remove_distance_limit(1, 2).unwrap();
        let before = *play.dynamics.as_ref().unwrap().body(1).unwrap();
        assert!(play
            .replace_streamed_static_scene(&Scene::default())
            .is_err());
        assert_eq!(play.dynamics.as_ref().unwrap().body(1), Some(&before));
        assert!(play.streamed_bodies.as_ref().unwrap().is_empty());
        let mut invalid = scene.clone();
        invalid.objects[0].transform.rotation[0] = 1.;
        assert!(
            PlaySession::new_streamed_with_colliders(&invalid, [0., 20., 0.], &[1, 2].into())
                .is_err()
        );
    }

    #[test]
    fn streamed_physics_rejects_changed_body_definitions_on_reentry() {
        let scene = streamed_physics_scene();
        let mut play =
            PlaySession::new_streamed_with_colliders(&scene, [0., 20., 0.], &[1, 2].into())
                .unwrap();
        play.set_box_velocity(1, [2., 0., 0.]).unwrap();
        play.replace_streamed_static_scene(&Scene::default())
            .unwrap();
        let mut changed = scene.clone();
        changed.box_colliders[0].body.as_mut().unwrap().mass = 2.;
        assert!(play.replace_streamed_static_scene(&changed).is_err());
        assert!(play.scene().objects.is_empty());
        assert_eq!(play.streamed_bodies.as_ref().unwrap().len(), 2);
        play.replace_streamed_static_scene(&scene).unwrap();
        assert_eq!(play.box_state(1).unwrap().velocity, [2., 0., 0.]);
        assert!(play.shift_local_frame([1., 0., 0.], false, false).is_err());
    }

    #[test]
    fn streamed_physics_cache_budget_failure_is_atomic() {
        let scene = streamed_physics_scene();
        let mut play =
            PlaySession::new_streamed_with_colliders(&scene, [0., 20., 0.], &[1, 2].into())
                .unwrap();
        let state = play.dynamics.as_ref().unwrap().streamed_state(1).unwrap();
        let archive = play.streamed_bodies.as_mut().unwrap();
        for id in 100..4196 {
            archive.insert(id, state);
        }
        assert!(play
            .replace_streamed_static_scene(&Scene::default())
            .is_err());
        assert!(play.box_state(1).is_some());
        assert_eq!(play.streamed_bodies.as_ref().unwrap().len(), 4096);
    }

    fn streamed_loaded(data: String) -> crate::LoadedSave {
        crate::LoadedSave {
            source: crate::SaveSource::Primary,
            original_version: 1,
            version: 1,
            data: data.into_bytes(),
        }
    }

    #[test]
    fn streamed_checkpoint_restores_resident_and_suspended_bodies() {
        use gana_core::WorldSceneCells;
        let scene = streamed_physics_scene();
        let catalog = WorldSceneCells::split(&scene, 100.)
            .unwrap()
            .catalog()
            .unwrap();
        let mut play =
            PlaySession::new_streamed_with_colliders(&scene, [0., 20., 0.], &[1, 2].into())
                .unwrap();
        play.set_box_velocity(1, [1., 2., 0.]).unwrap();
        play.set_body_buoyancy(1, Some(crate::Buoyancy::default()))
            .unwrap();
        play.set_box_solver_iterations(8).unwrap();
        play.advance(1. / 60.).unwrap();
        let expected = play.dynamics.as_ref().unwrap().streamed_state(1).unwrap();
        let changes = crate::WorldChanges::default();
        let resident = play.encode_game_checkpoint(42, &changes, &catalog).unwrap();
        play.replace_streamed_static_scene(&Scene::default())
            .unwrap();
        let root =
            std::env::temp_dir().join(format!("gana-streamed-checkpoint-{}", std::process::id()));
        let store = crate::SaveStore::new(root.clone(), 1).unwrap();
        play.save_game_checkpoint(&store, "suspended", 42, &changes, &catalog)
            .unwrap();
        let mut fresh = PlaySession::new_streamed_with_colliders(
            &Scene::default(),
            [0., 20., 0.],
            &[1, 2].into(),
        )
        .unwrap();
        fresh
            .load_game_checkpoint(
                &store,
                "suspended",
                42,
                crate::SaveRecovery::PrimaryOnly,
                &catalog,
                |_, data| Ok(data.to_vec()),
            )
            .unwrap();
        assert_eq!(fresh.streamed_bodies.as_ref().unwrap().len(), 2);
        fresh.replace_streamed_static_scene(&scene).unwrap();
        let restored = fresh.dynamics.as_ref().unwrap().streamed_state(1).unwrap();
        assert_eq!(restored.body, expected.body);
        assert_eq!(restored.buoyancy, expected.buoyancy);
        assert_eq!(fresh.dynamics.as_ref().unwrap().solver_iterations(), 8);
        assert_eq!(fresh.distance_limit_diagnostics().len(), 1);
        fresh.set_box_velocity(1, [9., 0., 0.]).unwrap();
        fresh
            .restore_game_checkpoint(streamed_loaded(resident), 42, &catalog)
            .unwrap();
        assert_eq!(
            fresh
                .dynamics
                .as_ref()
                .unwrap()
                .streamed_state(1)
                .unwrap()
                .body,
            expected.body
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn streamed_migration_checkpoint_restores_suspended_ownership_atomically() {
        use gana_core::{CellCoord, WorldSceneCells};
        let mut scene = streamed_physics_scene();
        scene.objects[0].transform.position[0] = 99.9;
        scene.objects[1].transform.position[0] = 98.;
        let catalog = WorldSceneCells::split(&scene, 100.)
            .unwrap()
            .catalog()
            .unwrap();
        let source = CellCoord { x: 0, z: 0 };
        let mut play =
            PlaySession::new_streamed_with_colliders(&scene, [0., 20., 0.], &[1, 2].into())
                .unwrap();
        assert!(play
            .register_streamed_body_migration(1, source, &catalog)
            .is_err());
        play.set_box_velocity(1, [20., 0., 0.]).unwrap();
        play.advance(1. / 60.).unwrap();
        let before_sync = play
            .encode_game_checkpoint(42, &crate::WorldChanges::default(), &catalog)
            .unwrap();
        assert!(before_sync.starts_with("gana-play-checkpoint 4\n"));
        play.register_streamed_body_migration(1, source, &catalog)
            .unwrap();
        let expected = play.streamed_body_migrations().unwrap();
        let mut early =
            PlaySession::new_streamed_with_colliders(&scene, [0., 20., 0.], &[1, 2].into())
                .unwrap();
        early
            .restore_game_checkpoint(streamed_loaded(before_sync), 42, &catalog)
            .unwrap();
        assert_eq!(early.streamed_body_migrations().unwrap(), expected);
        play.replace_streamed_static_scene(&Scene::default())
            .unwrap();
        let payload = play
            .encode_game_checkpoint(42, &crate::WorldChanges::default(), &catalog)
            .unwrap();
        assert!(payload.starts_with("gana-play-checkpoint 4\n"));
        let mut fresh = PlaySession::new_streamed_with_colliders(
            &Scene::default(),
            [0., 20., 0.],
            &[1, 2].into(),
        )
        .unwrap();
        fresh
            .restore_game_checkpoint(streamed_loaded(payload.clone()), 42, &catalog)
            .unwrap();
        assert_eq!(fresh.streamed_body_migrations().unwrap(), expected);
        let corrupt = payload.replace(
            "gana-streamed-migrations 1\n1 0 0\n",
            "gana-streamed-migrations 1\n1 9 9\n",
        );
        assert_ne!(corrupt, payload);
        assert!(fresh
            .restore_game_checkpoint(streamed_loaded(corrupt), 42, &catalog)
            .is_err());
        assert_eq!(fresh.streamed_body_migrations().unwrap(), expected);
        fresh.replace_streamed_static_scene(&scene).unwrap();
        assert_eq!(fresh.box_state(1).unwrap().position, expected[0].position);
        assert_eq!(fresh.streamed_body_migrations().unwrap(), expected);
    }

    #[test]
    fn streamed_checkpoint_rejects_corruption_atomically_and_resets_unlisted_bodies() {
        use gana_core::WorldSceneCells;
        let scene = streamed_physics_scene();
        let catalog = WorldSceneCells::split(&scene, 100.)
            .unwrap()
            .catalog()
            .unwrap();
        let changes = crate::WorldChanges::default();
        let empty = PlaySession::new_streamed_with_colliders(
            &Scene::default(),
            [0., 20., 0.],
            &[1, 2].into(),
        )
        .unwrap();
        let payload = empty
            .encode_game_checkpoint(42, &changes, &catalog)
            .unwrap();
        let mut play =
            PlaySession::new_streamed_with_colliders(&scene, [0., 20., 0.], &[1, 2].into())
                .unwrap();
        play.set_box_velocity(1, [7., 0., 0.]).unwrap();
        let before = *play.dynamics.as_ref().unwrap().body(1).unwrap();
        let corrupt = payload.replace("gana-streamed-physics 1", "gana-streamed-physics 9");
        assert!(play
            .restore_game_checkpoint(streamed_loaded(corrupt), 42, &catalog)
            .is_err());
        assert_eq!(play.dynamics.as_ref().unwrap().body(1), Some(&before));
        assert!(play
            .restore_game_checkpoint(streamed_loaded(payload.clone()), 43, &catalog)
            .is_err());
        assert_eq!(play.dynamics.as_ref().unwrap().body(1), Some(&before));
        play.restore_game_checkpoint(streamed_loaded(payload), 42, &catalog)
            .unwrap();
        assert_eq!(
            play.dynamics.as_ref().unwrap().body(1).unwrap().velocity,
            [0.; 3]
        );
        assert_eq!(
            play.scene.objects[0].transform.position,
            scene.objects[0].transform.position
        );
    }

    #[test]
    fn streamed_physics_checkpoint_rejects_invalid_records() {
        let scene = streamed_physics_scene();
        let play = PlaySession::new_streamed_with_colliders(&scene, [0., 20., 0.], &[1, 2].into())
            .unwrap();
        let solver = play.dynamics.as_ref().unwrap();
        let states = PlaySession::initial_streamed_bodies(Some(solver));
        let encoded = solver.encode_streamed_checkpoint(&states).unwrap();
        let record = encoded
            .lines()
            .find(|line| line.starts_with("body "))
            .unwrap();
        assert!(BoxDynamics::decode_streamed_checkpoint(&format!("{encoded}{record}\n")).is_err());
        assert!(BoxDynamics::decode_streamed_checkpoint(&encoded.replacen(
            "settings ",
            "settings 7fc00000 ",
            1
        ))
        .is_err());
        let corrupt = record.replacen("body 1 ", "body 1 7fc00000 ", 1);
        assert!(
            BoxDynamics::decode_streamed_checkpoint(&encoded.replace(record, &corrupt)).is_err()
        );
        assert!(
            BoxDynamics::decode_streamed_checkpoint(&format!("{encoded}unexpected\n")).is_err()
        );
        let (_, decoded) = BoxDynamics::decode_streamed_checkpoint(&encoded).unwrap();
        assert_eq!(decoded[&1].body, states[&1].body);
    }

    #[test]
    fn streamed_terrain_comparison_ignores_unrelated_cells() {
        use gana_core::{HeightField, MeshAsset, SceneObject, TerrainAsset};
        let mut scene = Scene::default();
        let field = HeightField::flat(5, 5, 1., 0.).unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Terrain".into(),
            transform: Default::default(),
        });
        let mut next = scene.clone();
        next.objects.push(SceneObject {
            id: 2,
            parent: None,
            mesh: None,
            material: None,
            name: "Unrelated".into(),
            transform: Default::default(),
        });
        assert!(PlaySession::same_streamed_terrain(&scene, &next).unwrap());
        next.objects[0].transform.position[0] = 2.;
        assert!(!PlaySession::same_streamed_terrain(&scene, &next).unwrap());
        next.objects[0].transform.position[0] = 0.;
        next.terrains[0].field = HeightField::flat(5, 5, 1., 1.).unwrap();
        assert!(!PlaySession::same_streamed_terrain(&scene, &next).unwrap());
    }

    #[test]
    fn authored_fixed_anchor_follows_hierarchy_and_rebases_with_session() {
        use gana_core::{
            BoxBody, BoxCollider, BoxDistanceLimit, SceneObject, Transform, WorldOrigin,
        };
        let mut scene = Scene::default();
        for (id, parent, x) in [(10, None, 10.), (1, Some(10), -10.), (2, None, 4.)] {
            scene.objects.push(SceneObject {
                id,
                parent,
                mesh: None,
                material: None,
                name: id.to_string(),
                transform: Transform {
                    position: [x, 0., 0.],
                    ..Default::default()
                },
            });
        }
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [0.1; 3],
            trigger: false,
            body: None,
        });
        scene.box_colliders.push(BoxCollider {
            object: 2,
            half_extents: [0.1; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        });
        scene.box_distance_limits.push(BoxDistanceLimit {
            a: 1,
            b: 2,
            min_distance: 1.,
            max_distance: 2.,
        });
        let mut rigid = crate::SceneRigidBoxes::from_scene_boxes(&scene).unwrap();
        rigid.step(1. / 60.).unwrap();
        assert!(rigid.world().distance_limit_diagnostics()[0].error.abs() < 0.001);
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        play.advance(1. / 60.).unwrap();
        let before = play.distance_limit_diagnostics()[0];
        assert!(before.error.abs() < 0.001);
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        play.rebase_origin(&mut origin, [5000., 0., 0.])
            .unwrap()
            .unwrap();
        let after = play.distance_limit_diagnostics()[0];
        assert!((before.current_distance - after.current_distance).abs() < 0.001);
        play.advance(1. / 60.).unwrap();
        assert!(play.distance_limit_diagnostics()[0].error.abs() < 0.001);
        let removed = play.remove_distance_limit(1, 2).unwrap();
        assert!(play.distance_limit_diagnostics().is_empty());
        let invalid = crate::DistanceLimitJoint {
            max_distance: f32::NAN,
            ..removed
        };
        assert!(play.add_distance_limit(invalid).is_err());
        assert!(play.distance_limit_diagnostics().is_empty());
        play.add_distance_limit(removed).unwrap();
        assert!(play.distance_limit_diagnostics()[0].error.abs() < 0.001);
    }

    #[test]
    fn graph_debug_preview_does_not_change_live_session() {
        let mut play = PlaySession::new(&Scene::default(), [0.0; 3]).unwrap();
        assert!(play.debug_graph_event(GraphEvent::Tick).is_err());
        let graph = Graph {
            nodes: vec![
                crate::GraphNode {
                    id: 1,
                    kind: crate::NodeKind::Tick,
                },
                crate::GraphNode {
                    id: 2,
                    kind: crate::NodeKind::Emit(17),
                },
            ],
            exec: vec![crate::ExecLink {
                from: 1,
                port: crate::ExecPort::Next,
                to: 2,
            }],
            ..Default::default()
        };
        play.attach_graph(&graph).unwrap();
        let mut debug = play.debug_graph_event(GraphEvent::Tick).unwrap();
        while debug.step().unwrap().is_some() {}
        assert_eq!(debug.finish().unwrap().1, vec![17]);
        assert_eq!(play.graph_state().unwrap().ticks(), 0);
        assert!(play.drain_graph_signals().is_empty());
    }

    #[test]
    fn play_rebase_preserves_scene_physics_and_interpolation() {
        use gana_core::{BoxBody, SceneObject, Transform, WorldOrigin};
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Parent".into(),
            transform: Transform {
                position: [5000., 3., 0.],
                ..Default::default()
            },
        });
        scene.objects.push(SceneObject {
            id: 2,
            parent: Some(1),
            mesh: None,
            material: None,
            name: "Child".into(),
            transform: Transform {
                position: [1., 0., 0.],
                ..Default::default()
            },
        });
        scene.objects.push(SceneObject {
            id: 3,
            parent: None,
            mesh: None,
            material: None,
            name: "Body".into(),
            transform: Transform {
                position: [5004., 3., 0.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: 3,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        });
        let mut play =
            PlaySession::new_with_colliders(&scene, [5000., 1., 0.], &scene.box_colliders).unwrap();
        play.advance(1. / 60.).unwrap();
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        let character_world = origin.to_world(play.character().position).unwrap();
        let render_world = origin.to_world(play.render_position()).unwrap();
        let body_world = origin
            .to_world(play.scene().world_transforms().unwrap()[1].translation)
            .unwrap();
        assert_eq!(
            play.rebase_origin(&mut origin, [5000., 1., 0.]).unwrap(),
            Some([5120., 0., 0.])
        );
        assert_eq!(
            origin.to_world(play.character().position).unwrap(),
            character_world
        );
        assert_eq!(
            origin.to_world(play.render_position()).unwrap(),
            render_world
        );
        assert_eq!(
            origin
                .to_world(play.scene().world_transforms().unwrap()[1].translation)
                .unwrap(),
            body_world
        );
        assert_eq!(play.scene().objects[1].transform.position, [1., 0., 0.]);
        assert_eq!(scene.objects[0].transform.position, [5000., 3., 0.]);
        let y = play.scene().objects[2].transform.position[1];
        play.advance(1. / 60.).unwrap();
        assert!(play.scene().objects[2].transform.position[1] < y);
        assert_eq!(
            play.rebase_origin(&mut origin, [5000., 1., 0.]).unwrap(),
            None
        );
    }

    #[test]
    fn play_rebase_rejects_invalid_observer_without_mutation() {
        let mut play = PlaySession::new(&Scene::default(), [5000., 0., 0.]).unwrap();
        let mut origin = gana_core::WorldOrigin::new(1024., 2048.).unwrap();
        let before_origin = origin;
        let before_character = play.character().clone();
        let before_render = play.render_position();
        assert!(play.rebase_origin(&mut origin, [f64::NAN, 0., 0.]).is_err());
        assert_eq!(origin, before_origin);
        assert_eq!(play.character(), &before_character);
        assert_eq!(play.render_position(), before_render);
    }

    #[test]
    fn character_tracked_rebase_preserves_motion_across_thresholds() {
        use crate::Action;
        use gana_core::WorldOrigin;
        let scene = Scene::default();
        let mut reference = PlaySession::new(&scene, [9.8, 5., 0.]).unwrap();
        let mut tracked = PlaySession::new(&scene, [9.8, 5., 0.]).unwrap();
        for play in [&mut reference, &mut tracked] {
            play.input().bind(1, Action::Right);
            play.input().set_key(1, true);
        }
        let mut origin = WorldOrigin::new(4., 10.).unwrap();
        let mut shifts = 0;
        for tick in 0..180 {
            if tick == 90 {
                for play in [&mut reference, &mut tracked] {
                    play.input().set_key(1, false);
                    play.input().bind(2, Action::Left);
                    play.input().set_key(2, true);
                }
            }
            reference.advance(1. / 60.).unwrap();
            tracked.advance(1. / 60.).unwrap();
            shifts += usize::from(tracked.rebase_at_character(&mut origin).unwrap().is_some());
            let world = origin.to_world(tracked.character.position).unwrap();
            let rendered = origin.to_world(tracked.render_position()).unwrap();
            for axis in 0..3 {
                assert!(
                    (world[axis] - f64::from(reference.character.position[axis])).abs() < 0.002
                );
                assert!(
                    (rendered[axis] - f64::from(reference.render_position()[axis])).abs() < 0.002
                );
            }
        }
        assert!(shifts >= 2);
    }

    #[test]
    fn play_rebase_preserves_static_rays_cameras_and_lights_across_shifts() {
        use gana_core::{
            PlayerStart, PointLight, SceneCamera, SceneObject, SpotLight, Transform, WorldOrigin,
        };
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Wall".into(),
            transform: Transform {
                position: [5000., 0., 5.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [1.; 3],
            trigger: false,
            body: None,
        });
        scene.player_start = Some(PlayerStart {
            position: [5000., 1., 0.],
            yaw: 0.,
            pitch: 0.,
        });
        scene.scene_camera = Some(SceneCamera {
            position: [5000., 3., -2.],
            yaw: 0.,
            pitch: 0.,
        });
        scene.point_lights.push(PointLight {
            position: [5000., 4., 5.],
            ..Default::default()
        });
        scene.spot_lights.push(SpotLight {
            point: PointLight {
                position: [5001., 4., 5.],
                ..Default::default()
            },
            ..Default::default()
        });
        let mut play =
            PlaySession::new_with_colliders(&scene, [5000., 1., 0.], &scene.box_colliders).unwrap();
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        let original_hit = play
            .raycast_scene([5000., 0., 0.], [0., 0., 1.], 10., false, None)
            .unwrap()
            .unwrap();
        for observer in [[5000., 0., 0.], [-5000., 0., 0.], [0., 0., 0.]] {
            play.rebase_origin(&mut origin, observer).unwrap();
            let ray = origin.to_local([5000., 0., 0.]).unwrap();
            let hit = play
                .raycast_scene(ray, [0., 0., 1.], 10., false, None)
                .unwrap()
                .unwrap();
            assert_eq!(hit.object, original_hit.object);
            assert_eq!(hit.distance, original_hit.distance);
            assert_eq!(hit.normal, original_hit.normal);
            assert_eq!(
                origin.to_world(hit.position).unwrap(),
                original_hit.position.map(f64::from)
            );
            assert_eq!(
                origin
                    .to_world(play.scene.player_start.unwrap().position)
                    .unwrap(),
                [5000., 1., 0.]
            );
            assert_eq!(
                origin
                    .to_world(play.scene.scene_camera.unwrap().position)
                    .unwrap(),
                [5000., 3., -2.]
            );
            assert_eq!(
                origin
                    .to_world(play.scene.point_lights[0].position)
                    .unwrap(),
                [5000., 4., 5.]
            );
            assert_eq!(
                origin
                    .to_world(play.scene.spot_lights[0].point.position)
                    .unwrap(),
                [5001., 4., 5.]
            );
        }
        assert_eq!(origin.position(), [0.; 3]);
    }

    #[test]
    fn play_rebase_preserves_static_and_moving_water_queries() {
        use gana_core::{BoxBody, MeshAsset, SceneObject, Transform, WorldOrigin};
        for moving in [false, true] {
            let mut scene = Scene::default();
            let mesh = scene
                .add_asset(
                    MeshAsset::new("Water".into(), gana_core::water_mesh().unwrap()).unwrap(),
                )
                .unwrap();
            scene.objects.push(SceneObject {
                id: 1,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: "Water".into(),
                transform: Transform {
                    position: [5000., 3., 0.],
                    ..Default::default()
                },
            });
            let boxes = if moving {
                vec![BoxCollider {
                    object: 1,
                    half_extents: [0.5; 3],
                    trigger: false,
                    body: Some(BoxBody::default()),
                }]
            } else {
                vec![]
            };
            let mut reference =
                PlaySession::new_with_colliders(&scene, [5000., 5., 0.], &boxes).unwrap();
            let mut shifted =
                PlaySession::new_with_colliders(&scene, [5000., 5., 0.], &boxes).unwrap();
            reference.set_water_waves(gana_core::WaterWaves::new(vec![]).unwrap());
            shifted.set_water_waves(gana_core::WaterWaves::new(vec![]).unwrap());
            let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
            shifted.rebase_origin(&mut origin, [5000., 0., 0.]).unwrap();
            assert_eq!(shifted.water_index.is_none(), moving);
            for _ in 0..3 {
                reference.advance(1. / 60.).unwrap();
                shifted.advance(1. / 60.).unwrap();
                let a = reference.water_at([5000., 2.5, 0.]).unwrap().unwrap();
                let b = shifted
                    .water_at(origin.to_local([5000., 2.5, 0.]).unwrap())
                    .unwrap()
                    .unwrap();
                assert_eq!(a.object, b.object);
                assert_eq!(a.normal, b.normal);
                assert_eq!(a.depth, b.depth);
                assert_eq!(
                    origin.to_world(b.surface).unwrap(),
                    a.surface.map(f64::from)
                );
            }
        }
    }

    #[test]
    fn coordinated_effect_rebase_is_atomic_and_preserves_motion_history() {
        use gana_core::{
            AudioClip, AudioEmitter, SceneAudioClip, SceneObject, SceneParticleEmitter, Transform,
            WorldOrigin,
        };
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Effects".into(),
            transform: Transform {
                position: [5000., 0., 0.],
                ..Default::default()
            },
        });
        scene.particle_emitters.push(SceneParticleEmitter {
            object: 1,
            seed: 42,
            autostart: false,
            settings: Default::default(),
        });
        scene.audio_clips.push(SceneAudioClip {
            id: 2,
            clip: AudioClip::new(8000, 1, vec![0.5; 64]).unwrap(),
        });
        scene.audio_emitters.push(AudioEmitter {
            object: 1,
            clip: 2,
            ..Default::default()
        });
        let mut play = PlaySession::new(&scene, [5000., 0., 0.]).unwrap();
        let mut particles = crate::SceneParticles::new(&scene).unwrap();
        particles.burst(1, 1).unwrap();
        let mut audio = crate::SceneAudio::new(&scene, 8000).unwrap();
        let mut motion = crate::ListenerMotion::default();
        motion.sample([5000., 0., 0.], 0.5);
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        let before = origin;
        assert!(play
            .rebase_origin_with_effects(
                &mut origin,
                [5000., 0., 0.],
                Some(&mut particles),
                None,
                None
            )
            .unwrap_err()
            .contains("audio"));
        audio
            .set_listener(crate::Listener {
                position: [-1e9, 0., 0.],
                ..Default::default()
            })
            .unwrap();
        assert!(play
            .rebase_origin_with_effects(
                &mut origin,
                [5000., 0., 0.],
                Some(&mut particles),
                Some(&mut audio),
                Some(&mut motion)
            )
            .is_err());
        assert_eq!(origin, before);
        assert_eq!(play.scene().objects[0].transform.position, [5000., 0., 0.]);
        let mut instances = Vec::new();
        particles.instances(&mut instances);
        assert_eq!(instances[0].position, [5000., 0., 0.]);
        audio
            .set_listener(crate::Listener {
                position: [5000., 0., 0.],
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            play.rebase_at_character_with_effects(
                &mut origin,
                Some(&mut particles),
                Some(&mut audio),
                Some(&mut motion)
            )
            .unwrap(),
            Some([5120., 0., 0.])
        );
        particles.instances(&mut instances);
        assert_eq!(instances[0].position, [-120., 0., 0.]);
        assert_eq!(motion.sample([-119., 0., 0.], 0.1), [10., 0., 0.]);
        particles.advance(play.scene(), 1. / 60.).unwrap();
        audio.update_positions_timed(play.scene(), 0.5).unwrap();
        let mut output = [0.; 8];
        audio.render(&mut output).unwrap();
        assert!(output.iter().any(|sample| *sample > 0.));
    }

    #[test]
    fn play_rebase_preserves_cinematic_keys_time_and_queued_markers() {
        use crate::{
            CameraInterpolation, CameraKey, CameraSequence, CinematicTimeline, TimelineEvent,
        };
        let timeline = |x: f32| {
            CinematicTimeline::new(
                CameraSequence::new(
                    vec![
                        CameraKey {
                            time: 0.,
                            position: [x, 0., 0.],
                            rotation: Default::default(),
                            vertical_fov: 60.,
                        },
                        CameraKey {
                            time: 2.,
                            position: [x + 4., 0., 0.],
                            rotation: Default::default(),
                            vertical_fov: 70.,
                        },
                    ],
                    CameraInterpolation::Cubic,
                )
                .unwrap(),
                vec![TimelineEvent {
                    time: 0.,
                    name: "start".into(),
                }],
                2.,
            )
            .unwrap()
        };
        let scene = Scene {
            cinematic_timeline: Some(timeline(5000.).encode().unwrap()),
            ..Default::default()
        };
        for override_timeline in [false, true] {
            let mut play = PlaySession::new(&scene, [5000., 0., 0.]).unwrap();
            if override_timeline {
                play.start_cinematic(timeline(5010.), false);
            } else {
                play.start_scene_cinematic(false).unwrap();
            }
            play.advance(1. / 60.).unwrap();
            let before = play.cinematic_pose().unwrap().unwrap();
            let mut origin = gana_core::WorldOrigin::new(1024., 2048.).unwrap();
            play.rebase_origin(&mut origin, [5000., 0., 0.]).unwrap();
            let after = play.cinematic_pose().unwrap().unwrap();
            assert!(
                (origin.to_world(after.position).unwrap()[0] - f64::from(before.position[0])).abs()
                    < 0.001
            );
            assert_eq!(after.rotation, before.rotation);
            assert_eq!(after.vertical_fov, before.vertical_fov);
            assert_eq!(play.drain_cinematic_events()[0].name, "start");
            play.start_scene_cinematic(false).unwrap();
            assert_eq!(
                origin
                    .to_world(play.cinematic_pose().unwrap().unwrap().position)
                    .unwrap(),
                [5000., 0., 0.]
            );
        }
    }

    #[test]
    fn play_rebase_preserves_screen_ui_and_graph_events() {
        use crate::{
            ExecLink, ExecPort, Graph, GraphNode, NodeKind, UiContent, UiDocument, UiInput,
            UiLength, UiNode,
        };
        let mut button = UiNode::panel(2, Some(1));
        button.content = UiContent::Button("Start".into());
        button.size = [UiLength::Pixels(50.); 2];
        let ui = UiDocument {
            nodes: vec![UiNode::panel(1, None), button],
        };
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::UiClick(2),
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::Emit(42),
                },
            ],
            exec: vec![ExecLink {
                from: 1,
                port: ExecPort::Next,
                to: 2,
            }],
            data: vec![],
        };
        let scene = Scene {
            visual_ui: Some(ui.encode().unwrap()),
            visual_graph: Some(graph.encode().unwrap()),
            ..Default::default()
        };
        let mut play = PlaySession::new(&scene, [5000., 0., 0.]).unwrap();
        play.ui_mut().unwrap().layout(100., 100.).unwrap();
        play.ui_input(UiInput::PointerDown([10., 10.]));
        let mut origin = gana_core::WorldOrigin::new(1024., 2048.).unwrap();
        play.rebase_origin(&mut origin, [5000., 0., 0.]).unwrap();
        play.ui_input(UiInput::PointerUp([10., 10.]));
        play.advance(1. / 60.).unwrap();
        assert_eq!(play.drain_graph_signals(), vec![42]);
        play.advance(1. / 60.).unwrap();
        assert!(play.drain_graph_signals().is_empty());
    }

    #[test]
    fn play_rebase_preserves_behavior_tiers_and_running_actions() {
        use crate::{
            BehaviorDocument, BehaviorMachineDocument, BehaviorNode, MachineDocumentState,
            SceneBehaviorDocument, SimulationLodConfig, SimulationTier,
        };
        use gana_core::{SceneObject, Transform, WorldOrigin};
        let mut scene = Scene::default();
        for (id, x) in [(1, 5000.), (2, 6000.)] {
            scene.objects.push(SceneObject {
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
        }
        let machine = BehaviorMachineDocument::new(
            vec![MachineDocumentState {
                name: "idle".into(),
                behavior: BehaviorDocument::new(vec![BehaviorNode::Action("wait".into())]).unwrap(),
            }],
            vec![],
            0,
        )
        .unwrap();
        let mut document = SceneBehaviorDocument::default();
        document.set(1, machine.clone()).unwrap();
        document.set(2, machine).unwrap();
        let mut play = PlaySession::new(&scene, [5000., 0., 0.]).unwrap();
        play.attach_scene_behaviors(&document, SimulationLodConfig::default(), 32)
            .unwrap();
        play.advance(1. / 60.).unwrap();
        assert_eq!(
            play.scene_behaviors().unwrap().tier(1),
            Some(SimulationTier::Full)
        );
        assert_eq!(
            play.scene_behaviors().unwrap().tier(2),
            Some(SimulationTier::Sleeping)
        );
        assert_eq!(
            play.scene_behaviors()
                .unwrap()
                .mailbox()
                .active_actions()
                .count(),
            1
        );
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        play.rebase_origin(&mut origin, [5000., 0., 0.]).unwrap();
        play.advance(1. / 60.).unwrap();
        let runtime = play.scene_behaviors().unwrap();
        assert_eq!(runtime.tier(1), Some(SimulationTier::Full));
        assert_eq!(runtime.tier(2), Some(SimulationTier::Sleeping));
        assert_eq!(runtime.mailbox().active_actions().count(), 1);
    }

    #[test]
    fn play_rebase_rejects_spatial_effects_without_mutation() {
        let mut scene = Scene::default();
        scene.objects.push(gana_core::SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Emitter".into(),
            transform: Default::default(),
        });
        scene
            .particle_emitters
            .push(gana_core::SceneParticleEmitter {
                object: 1,
                seed: 0,
                autostart: true,
                settings: Default::default(),
            });
        let mut play = PlaySession::new(&scene, [5000., 0., 0.]).unwrap();
        let mut origin = gana_core::WorldOrigin::new(1024., 2048.).unwrap();
        let before_origin = origin;
        let before_character = play.character().clone();
        assert!(play
            .rebase_origin(&mut origin, [5000., 0., 0.])
            .unwrap_err()
            .contains("particles"));
        assert_eq!(origin, before_origin);
        assert_eq!(play.character(), &before_character);
        assert_eq!(play.scene().objects[0].transform.position, [0.; 3]);
    }

    #[test]
    fn network_ticks_match_local_world_movement_and_reject_invalid_input() {
        use crate::{Action, InputFrame};
        let scene = Scene::default();
        let mut local = PlaySession::new(&scene, [0.; 3]).unwrap();
        let mut network = PlaySession::new(&scene, [0.; 3]).unwrap();
        local.input().bind(1, Action::Right);
        local.input().set_key(1, true);
        let frame = InputFrame {
            movement: [1., 0.],
            ..Default::default()
        };
        for _ in 0..60 {
            local.advance(1. / 60.).unwrap();
            assert_eq!(network.advance_network_tick(frame).unwrap().steps, 1);
        }
        assert_eq!(local.character(), network.character());
        let previous = network.character().clone();
        assert!(network
            .advance_network_tick(InputFrame {
                movement: [f32::NAN, 0.],
                ..frame
            })
            .is_err());
        assert!(network
            .advance_network_tick(InputFrame {
                movement: [2., 0.],
                ..frame
            })
            .is_err());
        network.set_paused(true);
        assert!(network.advance_network_tick(frame).is_err());
        assert_eq!(network.character(), &previous);
    }

    #[test]
    fn named_cinematic_markers_filter_by_stable_name() {
        use crate::{
            cinematic_marker_id, CameraInterpolation, CameraKey, CameraSequence, CinematicTimeline,
            ExecLink, ExecPort, GraphNode, NodeKind, TimelineEvent,
        };
        assert_eq!(cinematic_marker_id("hello"), 0xa430d84680aabd0b);
        let camera = CameraSequence::new(
            vec![CameraKey {
                time: 0.,
                position: [0.; 3],
                rotation: Default::default(),
                vertical_fov: 60.,
            }],
            CameraInterpolation::Linear,
        )
        .unwrap();
        let timeline = CinematicTimeline::new(
            camera,
            vec![
                TimelineEvent {
                    time: 0.,
                    name: "door".into(),
                },
                TimelineEvent {
                    time: 0.,
                    name: "light".into(),
                },
            ],
            1.,
        )
        .unwrap();
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::NamedCinematicMarker(cinematic_marker_id("door")),
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::Emit(1),
                },
                GraphNode {
                    id: 3,
                    kind: NodeKind::NamedCinematicMarker(cinematic_marker_id("light")),
                },
                GraphNode {
                    id: 4,
                    kind: NodeKind::Emit(2),
                },
            ],
            exec: vec![
                ExecLink {
                    from: 1,
                    port: ExecPort::Next,
                    to: 2,
                },
                ExecLink {
                    from: 3,
                    port: ExecPort::Next,
                    to: 4,
                },
            ],
            data: vec![],
        };
        let text = graph.encode().unwrap();
        assert_eq!(Graph::decode(&text).unwrap(), graph);
        let scene = Scene {
            cinematic_timeline: Some(timeline.encode().unwrap()),
            visual_graph: Some(text),
            ..Default::default()
        };
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        play.start_scene_cinematic(false).unwrap();
        play.advance(1. / 60.).unwrap();
        assert_eq!(play.drain_graph_signals(), vec![1, 2]);
    }

    #[test]
    fn cinematic_markers_trigger_graph_once_per_crossing() {
        use crate::{
            CameraInterpolation, CameraKey, CameraSequence, CinematicTimeline, ExecLink, ExecPort,
            GraphNode, NodeKind, TimelineEvent,
        };
        let camera = CameraSequence::new(
            vec![CameraKey {
                time: 0.,
                position: [0.; 3],
                rotation: Default::default(),
                vertical_fov: 60.,
            }],
            CameraInterpolation::Linear,
        )
        .unwrap();
        let timeline = CinematicTimeline::new(
            camera,
            vec![
                TimelineEvent {
                    time: 0.,
                    name: "start".into(),
                },
                TimelineEvent {
                    time: 2. / 60.,
                    name: "a".into(),
                },
                TimelineEvent {
                    time: 2. / 60.,
                    name: "b".into(),
                },
            ],
            1.,
        )
        .unwrap();
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::CinematicMarker,
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::Emit(42),
                },
            ],
            exec: vec![ExecLink {
                from: 1,
                port: ExecPort::Next,
                to: 2,
            }],
            data: vec![],
        };
        let scene = Scene {
            cinematic_timeline: Some(timeline.encode().unwrap()),
            visual_graph: Some(graph.encode().unwrap()),
            ..Default::default()
        };
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        play.start_scene_cinematic(false).unwrap();
        play.advance(3. / 60.).unwrap();
        assert_eq!(play.drain_graph_signals(), vec![42, 42, 42]);
        assert_eq!(play.drain_cinematic_events().len(), 3);
        play.seek_cinematic(0.).unwrap();
        play.advance(1. / 60.).unwrap();
        assert!(play.drain_graph_signals().is_empty());
        play.set_paused(true);
        play.step_once().unwrap();
        assert_eq!(play.drain_graph_signals(), vec![42, 42]);
    }

    #[test]
    fn graph_plays_scene_cinematic_on_simulation_tick() {
        use crate::{
            CameraInterpolation, CameraKey, CameraSequence, CinematicTimeline, ExecLink, ExecPort,
            GraphNode, NodeKind, TimelineEvent,
        };
        let camera = CameraSequence::new(
            vec![
                CameraKey {
                    time: 0.,
                    position: [0.; 3],
                    rotation: Default::default(),
                    vertical_fov: 60.,
                },
                CameraKey {
                    time: 1.,
                    position: [60., 0., 0.],
                    rotation: Default::default(),
                    vertical_fov: 60.,
                },
            ],
            CameraInterpolation::Linear,
        )
        .unwrap();
        let timeline = CinematicTimeline::new(
            camera,
            vec![TimelineEvent {
                time: 0.,
                name: "cue".into(),
            }],
            1.,
        )
        .unwrap();
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::Tick,
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::EveryTicks(2),
                },
                GraphNode {
                    id: 3,
                    kind: NodeKind::PlaySceneCinematic,
                },
            ],
            exec: vec![
                ExecLink {
                    from: 1,
                    port: ExecPort::Next,
                    to: 2,
                },
                ExecLink {
                    from: 2,
                    port: ExecPort::Next,
                    to: 3,
                },
            ],
            data: vec![],
        };
        let encoded = graph.encode().unwrap();
        assert_eq!(Graph::decode(&encoded).unwrap(), graph);
        let mut missing = PlaySession::new(&Scene::default(), [0.; 3]).unwrap();
        assert!(missing.attach_graph(&graph).is_err());
        let scene = Scene {
            cinematic_timeline: Some(timeline.encode().unwrap()),
            visual_graph: Some(encoded),
            ..Default::default()
        };
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        assert!(play.cinematic_pose().unwrap().is_none());
        play.advance(3. / 60.).unwrap();
        let pose = play.cinematic_pose().unwrap().unwrap();
        assert!((pose.position[0] - 1.).abs() < 0.001);
        assert_eq!(play.drain_cinematic_events()[0].name, "cue");
        play.set_paused(true);
        play.step_once().unwrap();
        assert!(play.cinematic_pose().unwrap().unwrap().position[0].abs() < 0.001);
    }

    #[test]
    fn streamed_cinematic_graph_and_checkpoint_survive_cell_replacement() {
        use crate::{
            CameraInterpolation, CameraKey, CameraSequence, CinematicTimeline, ExecLink, ExecPort,
            GraphNode, NodeKind, TimelineEvent,
        };
        use gana_core::{SceneObject, WorldSceneCells};
        let camera = CameraSequence::new(
            vec![CameraKey {
                time: 0.,
                position: [20., 3., 0.],
                rotation: Default::default(),
                vertical_fov: 60.,
            }],
            CameraInterpolation::Linear,
        )
        .unwrap();
        let timeline = CinematicTimeline::new(
            camera,
            vec![TimelineEvent {
                time: 2. / 60.,
                name: "cue".into(),
            }],
            1.,
        )
        .unwrap();
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::Start,
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::PlaySceneCinematic,
                },
                GraphNode {
                    id: 3,
                    kind: NodeKind::CinematicMarker,
                },
                GraphNode {
                    id: 4,
                    kind: NodeKind::Emit(42),
                },
            ],
            exec: vec![
                ExecLink {
                    from: 1,
                    port: ExecPort::Next,
                    to: 2,
                },
                ExecLink {
                    from: 3,
                    port: ExecPort::Next,
                    to: 4,
                },
            ],
            data: vec![],
        };
        let mut scene = Scene {
            cinematic_timeline: Some(timeline.encode().unwrap()),
            visual_graph: Some(graph.encode().unwrap()),
            ..Default::default()
        };
        let empty = scene.clone();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Cell".into(),
            transform: Default::default(),
        });
        let catalog = WorldSceneCells::split(&scene, 10.)
            .unwrap()
            .catalog()
            .unwrap();
        let mut play =
            PlaySession::new_streamed_with_colliders(&scene, [0.; 3], &[1].into()).unwrap();
        assert!(play.cinematic_pose().unwrap().is_some());
        play.advance(1. / 60.).unwrap();
        let payload = play
            .encode_game_checkpoint(1, &crate::WorldChanges::default(), &catalog)
            .unwrap();
        play.replace_streamed_static_scene(&empty).unwrap();
        play.advance(2. / 60.).unwrap();
        assert_eq!(play.drain_graph_signals(), vec![42]);
        play.restore_game_checkpoint(streamed_loaded(payload), 1, &catalog)
            .unwrap();
        play.replace_streamed_static_scene(&scene).unwrap();
        play.advance(2. / 60.).unwrap();
        assert_eq!(play.drain_graph_signals(), vec![42]);
        assert_eq!(play.drain_cinematic_events()[0].name, "cue");
        let mut changed = scene.clone();
        changed.cinematic_timeline = None;
        assert!(play.replace_streamed_static_scene(&changed).is_err());
        assert!(play.cinematic_pose().unwrap().is_some());
    }

    #[test]
    fn scene_cinematic_validates_on_load_and_starts_on_request() {
        use crate::{
            CameraInterpolation, CameraKey, CameraSequence, CinematicTimeline, TimelineEvent,
        };
        let camera = CameraSequence::new(
            vec![CameraKey {
                time: 0.,
                position: [2., 3., 4.],
                rotation: Default::default(),
                vertical_fov: 60.,
            }],
            CameraInterpolation::Linear,
        )
        .unwrap();
        let timeline = CinematicTimeline::new(
            camera,
            vec![TimelineEvent {
                time: 0.,
                name: "opening".into(),
            }],
            1.,
        )
        .unwrap();
        let scene = Scene {
            cinematic_timeline: Some(timeline.encode().unwrap()),
            ..Default::default()
        };
        let scene =
            gana_core::scene_io::decode(&gana_core::scene_io::encode(&scene).unwrap()).unwrap();
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        assert!(play.cinematic_pose().unwrap().is_none());
        play.start_scene_cinematic(false).unwrap();
        assert_eq!(
            play.cinematic_pose().unwrap().unwrap().position,
            [2., 3., 4.]
        );
        play.advance(1. / 60.).unwrap();
        assert_eq!(play.drain_cinematic_events()[0].name, "opening");
        play.stop_cinematic();
        play.start_scene_cinematic(true).unwrap();
        assert!(PlaySession::new(&Scene::default(), [0.; 3])
            .unwrap()
            .start_scene_cinematic(false)
            .is_err());
        let invalid = Scene {
            cinematic_timeline: Some("gana-cinematic 1\n".into()),
            ..Default::default()
        };
        assert!(PlaySession::new(&invalid, [0.; 3]).is_err());
    }

    #[test]
    fn session_cinematic_uses_simulated_time_and_restores_camera() {
        use crate::{
            CameraInterpolation, CameraKey, CameraSequence, CinematicTimeline, TimelineEvent,
        };
        let camera = CameraSequence::new(
            vec![
                CameraKey {
                    time: 0.,
                    position: [0.; 3],
                    rotation: Default::default(),
                    vertical_fov: 45.,
                },
                CameraKey {
                    time: 1.,
                    position: [10., 0., 0.],
                    rotation: Default::default(),
                    vertical_fov: 75.,
                },
            ],
            CameraInterpolation::Linear,
        )
        .unwrap();
        let timeline = CinematicTimeline::new(
            camera,
            vec![TimelineEvent {
                time: 0.5,
                name: "cue".into(),
            }],
            1.,
        )
        .unwrap();
        let mut play = PlaySession::new(&Scene::default(), [0.; 3]).unwrap();
        let rig = crate::CameraRig::default();
        play.start_cinematic(timeline, false);
        for _ in 0..30 {
            play.advance(1. / 60.).unwrap();
        }
        let pose = play.cinematic_pose().unwrap().unwrap();
        assert!((pose.position[0] - 5.).abs() < 0.001);
        assert!((pose.vertical_fov - 60.).abs() < 0.001);
        assert_eq!(
            play.camera_pose(&rig, 0., 0.).unwrap().position,
            pose.position
        );
        assert_eq!(play.drain_cinematic_events()[0].name, "cue");
        play.set_cinematic_playing(false).unwrap();
        play.advance(1. / 60.).unwrap();
        assert_eq!(
            play.cinematic_pose().unwrap().unwrap().position,
            pose.position
        );
        play.seek_cinematic(0.25).unwrap();
        assert!(play.drain_cinematic_events().is_empty());
        assert!(play.seek_cinematic(f64::NAN).is_err());
        play.set_paused(true);
        play.set_cinematic_playing(true).unwrap();
        play.step_once().unwrap();
        assert!(play.cinematic_pose().unwrap().unwrap().position[0] > 2.5);
        play.stop_cinematic();
        assert!(play.cinematic_pose().unwrap().is_none());
        assert!(play.set_cinematic_playing(true).is_err());
        assert!(play.camera_pose(&rig, 0., 0.).is_ok());
    }

    #[test]
    fn graph_switches_declared_locales_on_start_and_tick() {
        use crate::{
            locale_id, ExecLink, ExecPort, GraphNode, LocalizationCatalog, NodeKind, PluralForm,
            UiContent, UiDocument, UiNode,
        };
        let mut catalog = LocalizationCatalog::new("en").unwrap();
        catalog
            .insert("en", "start", PluralForm::Other, "Start".into())
            .unwrap();
        catalog
            .insert("fr", "start", PluralForm::Other, "Jouer".into())
            .unwrap();
        let mut button = UiNode::panel(2, Some(1));
        button.content = UiContent::Button("Fallback".into());
        button.localization_key = Some("start".into());
        let ui = UiDocument {
            nodes: vec![UiNode::panel(1, None), button],
        };
        let graph = Graph {
            nodes: [
                NodeKind::Start,
                NodeKind::SetLocale(locale_id("fr").unwrap()),
                NodeKind::Tick,
                NodeKind::SetLocale(locale_id("en").unwrap()),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, kind)| GraphNode {
                id: i as u32 + 1,
                kind,
            })
            .collect(),
            exec: vec![
                ExecLink {
                    from: 1,
                    port: ExecPort::Next,
                    to: 2,
                },
                ExecLink {
                    from: 3,
                    port: ExecPort::Next,
                    to: 4,
                },
            ],
            data: vec![],
        };
        let encoded = graph.encode().unwrap();
        assert_eq!(Graph::decode(&encoded).unwrap(), graph);
        let scene = Scene {
            visual_graph: Some(encoded),
            visual_ui: Some(ui.encode().unwrap()),
            localization_catalog: Some(catalog.encode().unwrap()),
            ..Default::default()
        };
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        assert_eq!(play.locale(), Some("fr"));
        assert!(play
            .ui_mut()
            .unwrap()
            .layout(800., 600.)
            .unwrap()
            .iter()
            .any(|d| d.content == UiContent::Button("Jouer".into())));
        play.advance(1. / 60.).unwrap();
        assert_eq!(play.locale(), Some("en"));
        play.set_paused(true);
        play.step_once().unwrap();
        assert_eq!(play.locale(), Some("en"));
        let mut invalid = graph.clone();
        invalid.nodes[1].kind = NodeKind::SetLocale(locale_id("de").unwrap());
        assert!(play.attach_graph(&invalid).is_err());
        assert_eq!(play.locale(), Some("en"));
        assert!(PlaySession::new(&Scene::default(), [0.; 3])
            .unwrap()
            .attach_graph(&graph)
            .is_err());
    }

    #[test]
    fn session_localization_switches_ui_and_preserves_graph_visibility() {
        use crate::{
            DataLink, ExecLink, ExecPort, GraphNode, LocalizationCatalog, NodeKind, PluralForm,
            UiContent, UiDocument, UiNode,
        };
        let mut catalog = LocalizationCatalog::new("en").unwrap();
        catalog
            .insert("en", "start", PluralForm::Other, "Start".into())
            .unwrap();
        catalog
            .insert("fr", "start", PluralForm::Other, "Jouer".into())
            .unwrap();
        let mut button = UiNode::panel(2, Some(1));
        button.content = UiContent::Button("Fallback".into());
        button.localization_key = Some("start".into());
        let ui = UiDocument {
            nodes: vec![UiNode::panel(1, None), button, UiNode::panel(3, Some(1))],
        };
        let graph = Graph {
            nodes: [
                NodeKind::Start,
                NodeKind::Bool(false),
                NodeKind::SetUiVisible(3),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, kind)| GraphNode {
                id: i as u32 + 1,
                kind,
            })
            .collect(),
            exec: vec![ExecLink {
                from: 1,
                port: ExecPort::Next,
                to: 3,
            }],
            data: vec![DataLink {
                from: 2,
                to: 3,
                input: 0,
            }],
        };
        let scene = Scene {
            visual_graph: Some(graph.encode().unwrap()),
            localization_catalog: Some(catalog.encode().unwrap()),
            visual_ui: Some(ui.encode().unwrap()),
            ..Default::default()
        };
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        assert_eq!(play.locale(), Some("en"));
        assert_eq!(play.translate("start", None).unwrap(), "Start");
        play.ui_mut().unwrap().layout(800., 600.).unwrap();
        play.set_locale("fr-CA").unwrap();
        assert_eq!(play.translate("start", None).unwrap(), "Jouer");
        assert!(play
            .ui_mut()
            .unwrap()
            .layout(800., 600.)
            .unwrap()
            .iter()
            .any(|d| d.content == UiContent::Button("Jouer".into())));
        assert!(play
            .ui_mut()
            .unwrap()
            .layout(800., 600.)
            .unwrap()
            .iter()
            .all(|d| d.id != 3));
        assert!(play.set_locale("bad tag").is_err());
        assert_eq!(play.locale(), Some("fr-ca"));
        let invalid = Scene {
            localization_catalog: Some("gana-localization 1\n".into()),
            ..Default::default()
        };
        assert!(PlaySession::new(&invalid, [0.; 3]).is_err());
        assert!(PlaySession::new(&Scene::default(), [0.; 3])
            .unwrap()
            .set_locale("en")
            .is_err());
    }

    #[test]
    fn scene_ui_is_validated_and_available_in_play() {
        let document = crate::UiDocument {
            nodes: vec![crate::UiNode::panel(1, None)],
        };
        let scene = Scene {
            visual_ui: Some(document.encode().unwrap()),
            ..Default::default()
        };
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        assert_eq!(play.ui_mut().unwrap().layout(800., 600.).unwrap().len(), 1);
        let invalid = Scene {
            visual_ui: Some("gana-ui 1\n".into()),
            ..Default::default()
        };
        assert!(PlaySession::new(&invalid, [0.; 3]).is_err());
    }

    #[test]
    fn scene_ui_input_queues_clicks_and_cancels_on_pause() {
        use crate::{UiContent, UiDocument, UiEvent, UiInput, UiLength, UiNode};
        let root = UiNode::panel(1, None);
        let mut button = UiNode::panel(2, Some(1));
        button.content = UiContent::Button("Play".into());
        button.size = [UiLength::Pixels(50.); 2];
        let scene = Scene {
            visual_ui: Some(
                UiDocument {
                    nodes: vec![root, button],
                }
                .encode()
                .unwrap(),
            ),
            ..Default::default()
        };
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        play.ui_mut().unwrap().layout(100., 100.).unwrap();
        assert_eq!(
            play.ui_input(UiInput::PointerDown([10., 10.])),
            Some(UiEvent::Focus(2))
        );
        play.set_paused(true);
        assert_eq!(play.ui_input(UiInput::PointerUp([10., 10.])), None);
        play.set_paused(false);
        assert_eq!(play.ui_input(UiInput::PointerUp([10., 10.])), None);
        assert_eq!(play.ui_input(UiInput::FocusNext), Some(UiEvent::Focus(2)));
        assert_eq!(play.ui_input(UiInput::Activate), Some(UiEvent::Click(2)));
        assert_eq!(
            play.drain_ui_events().collect::<Vec<_>>(),
            vec![UiEvent::Focus(2), UiEvent::Focus(2), UiEvent::Click(2)]
        );
    }

    #[test]
    fn ui_click_graph_runs_once_on_the_next_tick() {
        use crate::{
            ExecLink, ExecPort, GraphNode, NodeKind, UiContent, UiDocument, UiInput, UiLength,
            UiNode,
        };
        let root = UiNode::panel(1, None);
        let mut button = UiNode::panel(2, Some(1));
        button.content = UiContent::Button("Start".into());
        button.size = [UiLength::Pixels(50.); 2];
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::UiClick(2),
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::Emit(42),
                },
            ],
            exec: vec![ExecLink {
                from: 1,
                port: ExecPort::Next,
                to: 2,
            }],
            data: vec![],
        };
        let scene = Scene {
            visual_ui: Some(
                UiDocument {
                    nodes: vec![root, button],
                }
                .encode()
                .unwrap(),
            ),
            visual_graph: Some(graph.encode().unwrap()),
            ..Default::default()
        };
        let restored =
            gana_core::scene_io::decode(&gana_core::scene_io::encode(&scene).unwrap()).unwrap();
        let mut play = PlaySession::new(&restored, [0.; 3]).unwrap();
        play.ui_mut().unwrap().layout(100., 100.).unwrap();
        play.ui_input(UiInput::PointerDown([10., 10.]));
        play.ui_input(UiInput::PointerUp([10., 10.]));
        play.advance(0.001).unwrap();
        assert!(play.drain_graph_signals().is_empty());
        play.advance(0.02).unwrap();
        assert_eq!(play.drain_graph_signals(), vec![42]);
        play.advance(0.05).unwrap();
        assert!(play.drain_graph_signals().is_empty());
        let invalid = Scene {
            visual_ui: None,
            ..scene
        };
        assert!(PlaySession::new(&invalid, [0.; 3]).is_err());
    }

    #[test]
    fn graph_visibility_controls_ui_subtrees_and_input() {
        use crate::{
            DataLink, ExecLink, ExecPort, GraphNode, NodeKind, UiContent, UiDocument, UiInput,
            UiLength, UiNode,
        };
        let root = UiNode::panel(1, None);
        let mut panel = UiNode::panel(2, Some(1));
        panel.size = [UiLength::Pixels(50.); 2];
        let mut child = UiNode::panel(3, Some(2));
        child.content = UiContent::Button("Hidden".into());
        let mut show = UiNode::panel(4, Some(1));
        show.content = UiContent::Button("Show".into());
        show.size = [UiLength::Pixels(30.); 2];
        show.offset = [60., 0.];
        let graph = Graph {
            nodes: [
                NodeKind::Start,
                NodeKind::Bool(false),
                NodeKind::SetUiVisible(2),
                NodeKind::UiClick(4),
                NodeKind::Bool(true),
                NodeKind::SetUiVisible(2),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, kind)| GraphNode {
                id: i as u32 + 1,
                kind,
            })
            .collect(),
            exec: vec![
                ExecLink {
                    from: 1,
                    port: ExecPort::Next,
                    to: 3,
                },
                ExecLink {
                    from: 4,
                    port: ExecPort::Next,
                    to: 6,
                },
            ],
            data: vec![
                DataLink {
                    from: 2,
                    to: 3,
                    input: 0,
                },
                DataLink {
                    from: 5,
                    to: 6,
                    input: 0,
                },
            ],
        };
        let scene = Scene {
            visual_ui: Some(
                UiDocument {
                    nodes: vec![root, panel, child, show],
                }
                .encode()
                .unwrap(),
            ),
            visual_graph: Some(graph.encode().unwrap()),
            ..Default::default()
        };
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        assert_eq!(play.ui_mut().unwrap().layout(100., 100.).unwrap().len(), 2);
        assert_eq!(play.ui_input(UiInput::PointerDown([10., 10.])), None);
        play.ui_input(UiInput::PointerDown([70., 10.]));
        play.ui_input(UiInput::PointerUp([70., 10.]));
        play.advance(0.02).unwrap();
        assert_eq!(play.ui_mut().unwrap().layout(100., 100.).unwrap().len(), 4);
        let invalid = Scene {
            visual_graph: Some(
                graph
                    .encode()
                    .unwrap()
                    .replace("set-ui-visible 2", "set-ui-visible 99"),
            ),
            ..scene
        };
        assert!(PlaySession::new(&invalid, [0.; 3]).is_err());
    }
    use crate::Action;

    #[test]
    fn scene_graph_starts_from_saved_layout_and_rejects_invalid_programs() {
        let text = "gana-graph 1\nnode 1 start\nnode 2 emit 9\nexec 1 next 2\nposition 1 32 54\nposition 2 260 54\n";
        let scene = Scene {
            visual_graph: Some(text.into()),
            ..Default::default()
        };
        let saved = gana_core::scene_io::encode(&scene).unwrap();
        let restored = gana_core::scene_io::decode(&saved).unwrap();
        let mut play = PlaySession::new(&restored, [0., 2., 0.]).unwrap();
        assert_eq!(play.drain_graph_signals(), vec![9]);
        let invalid = Scene {
            visual_graph: Some(text.replace("position 2 260 54", "position 99 260 54")),
            ..Default::default()
        };
        assert!(PlaySession::new(&invalid, [0.; 3]).is_err());
    }

    #[test]
    fn audio_interaction_works_without_a_graph() {
        use gana_core::{
            AudioClip, AudioEmitter, AudioStart, BoxCollider, SceneAudioClip, SceneObject,
            Transform,
        };
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Speaker".into(),
                transform: Transform {
                    position: [0., 1.6, 2.],
                    ..Default::default()
                },
            }],
            box_colliders: vec![BoxCollider {
                object: 1,
                half_extents: [0.5; 3],
                trigger: false,
                body: None,
            }],
            audio_clips: vec![SceneAudioClip {
                id: 2,
                clip: AudioClip::new(8_000, 1, vec![0.5]).unwrap(),
            }],
            audio_emitters: vec![AudioEmitter {
                object: 1,
                clip: 2,
                start: AudioStart::Interact,
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut play =
            PlaySession::new_with_colliders(&scene, [0.; 3], &scene.box_colliders).unwrap();
        play.set_view_direction(0., 0.).unwrap();
        assert!(play.interaction_prompt().unwrap());
        play.input().bind(69, Action::Interact);
        play.input().set_key(69, true);
        play.advance(1. / 60.).unwrap();
        assert_eq!(play.drain_audio_interactions(), vec![1]);
        play.advance(1. / 60.).unwrap();
        assert!(play.drain_audio_interactions().is_empty());
    }

    #[test]
    fn object_interaction_requires_a_visible_in_reach_collider() {
        use crate::{DataLink, ExecLink, ExecPort, GraphNode, NodeKind};
        use gana_core::{BoxCollider, SceneObject, Transform};
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Switch".into(),
            transform: Transform {
                position: [0., 1.6, 2.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: None,
        });
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::InteractObject(1),
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::Emit(8),
                },
            ],
            exec: vec![ExecLink {
                from: 1,
                port: ExecPort::Next,
                to: 2,
            }],
            data: vec![],
        };
        let mut graph = Graph::decode(&graph.encode().unwrap()).unwrap();
        let mut play =
            PlaySession::new_with_colliders(&scene, [0.; 3], &scene.box_colliders).unwrap();
        play.attach_graph(&graph).unwrap();
        play.set_view_direction(0., 0.).unwrap();
        assert_eq!(play.interaction_target([0.; 3]).unwrap(), Some(1));
        assert!(play.interaction_prompt().unwrap());
        play.input().bind(69, Action::Interact);
        play.input().set_key(69, true);
        play.advance(1. / 60.).unwrap();
        assert_eq!(play.drain_graph_signals(), vec![8]);
        play.input().set_key(69, false);
        play.input().set_key(69, true);
        play.set_view_direction(std::f32::consts::PI, 0.).unwrap();
        assert!(!play.interaction_prompt().unwrap());
        play.advance(1. / 60.).unwrap();
        assert!(play.drain_graph_signals().is_empty());
        assert!(play.set_view_direction(0., f32::NAN).is_err());
        graph.nodes.extend([
            GraphNode {
                id: 3,
                kind: NodeKind::Start,
            },
            GraphNode {
                id: 4,
                kind: NodeKind::SetVisible(1),
            },
            GraphNode {
                id: 5,
                kind: NodeKind::Bool(false),
            },
        ]);
        graph.exec.push(ExecLink {
            from: 3,
            port: ExecPort::Next,
            to: 4,
        });
        graph.data.push(DataLink {
            from: 5,
            to: 4,
            input: 0,
        });
        play.attach_graph(&graph).unwrap();
        play.set_view_direction(0., 0.).unwrap();
        assert!(!play.object_visible(1));
        assert_eq!(play.interaction_target([0.; 3]).unwrap(), Some(1));
        assert!(!play.interaction_prompt().unwrap());
        play.input().set_key(69, false);
        play.input().set_key(69, true);
        play.advance(1. / 60.).unwrap();
        assert!(play.drain_graph_signals().is_empty());
    }

    #[test]
    fn interact_event_runs_once_per_press_even_between_ticks() {
        use crate::{ExecLink, ExecPort, GraphNode, NodeKind};
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::Interact,
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::Emit(17),
                },
            ],
            exec: vec![ExecLink {
                from: 1,
                port: ExecPort::Next,
                to: 2,
            }],
            data: vec![],
        };
        let graph = Graph::decode(&graph.encode().unwrap()).unwrap();
        let mut play = PlaySession::new(&Scene::default(), [0., 2., 0.]).unwrap();
        play.attach_graph(&graph).unwrap();
        play.input().bind(69, Action::Interact);
        play.input().set_key(69, true);
        play.input().set_key(69, false);
        play.advance(2. / 60.).unwrap();
        assert_eq!(play.drain_graph_signals(), vec![17]);
        play.advance(1. / 60.).unwrap();
        assert!(play.drain_graph_signals().is_empty());
        play.input().set_key(69, true);
        play.advance(1. / 60.).unwrap();
        assert_eq!(play.drain_graph_signals(), vec![17]);
    }

    #[test]
    fn graph_sun_intensity_updates_play_snapshot() {
        use crate::{DataLink, ExecLink, ExecPort, GraphNode, NodeKind};
        let scene = Scene::default();
        let graph = Graph {
            nodes: [
                (1, NodeKind::Start),
                (2, NodeKind::Number(12.)),
                (3, NodeKind::SetSunIntensity),
                (4, NodeKind::Tick),
                (5, NodeKind::Number(0.25)),
                (6, NodeKind::SetSunIntensity),
            ]
            .into_iter()
            .map(|(id, kind)| GraphNode { id, kind })
            .collect(),
            exec: [(1, 3), (4, 6)]
                .into_iter()
                .map(|(from, to)| ExecLink {
                    from,
                    to,
                    port: ExecPort::Next,
                })
                .collect(),
            data: [(2, 3), (5, 6)]
                .into_iter()
                .map(|(from, to)| DataLink { from, to, input: 0 })
                .collect(),
        };
        let graph = Graph::decode(&graph.encode().unwrap()).unwrap();
        let mut play = PlaySession::new_with_colliders(&scene, [0.; 3], &[]).unwrap();
        play.attach_graph(&graph).unwrap();
        assert_eq!(play.scene().lighting.intensity, 8.);
        play.advance(1. / 60.).unwrap();
        assert_eq!(play.scene().lighting.intensity, 0.25);
        assert_ne!(scene.lighting.intensity, 0.25);
    }

    #[test]
    fn graph_visibility_changes_on_start_and_tick_without_changing_scene() {
        use crate::{DataLink, ExecLink, ExecPort, GraphNode, NodeKind};
        use gana_core::{SceneObject, Transform};
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 42,
            parent: None,
            mesh: None,
            material: None,
            name: "Door".into(),
            transform: Transform::default(),
        });
        let graph = Graph {
            nodes: [
                (1, NodeKind::Start),
                (2, NodeKind::Bool(false)),
                (3, NodeKind::SetVisible(42)),
                (4, NodeKind::Tick),
                (5, NodeKind::Bool(true)),
                (6, NodeKind::SetVisible(42)),
            ]
            .into_iter()
            .map(|(id, kind)| GraphNode { id, kind })
            .collect(),
            exec: vec![
                ExecLink {
                    from: 1,
                    port: ExecPort::Next,
                    to: 3,
                },
                ExecLink {
                    from: 4,
                    port: ExecPort::Next,
                    to: 6,
                },
            ],
            data: vec![
                DataLink {
                    from: 2,
                    to: 3,
                    input: 0,
                },
                DataLink {
                    from: 5,
                    to: 6,
                    input: 0,
                },
            ],
        };
        let restored = Graph::decode(&graph.encode().unwrap()).unwrap();
        let mut play = PlaySession::new(&scene, [0., 2., 0.]).unwrap();
        play.attach_graph(&restored).unwrap();
        assert!(!play.object_visible(42));
        assert!(play.object_visible(7));
        play.advance(1. / 60.).unwrap();
        assert!(play.object_visible(42));
        assert_eq!(play.scene(), &scene);
        let mut invalid = restored;
        invalid.nodes[2].kind = NodeKind::SetVisible(99);
        assert!(play.attach_graph(&invalid).is_err());
        assert!(play.object_visible(42));
    }

    #[test]
    fn play_checkpoint_restores_distance_anchors_and_rejects_moved_anchors() {
        use gana_core::{BoxBody, BoxCollider, SceneObject, Transform, WorldSceneCells};
        let mut scene = Scene::default();
        for (id, x) in [(1, 0.), (2, 5.)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: id.to_string(),
                transform: Transform {
                    position: [x, 2., 0.],
                    ..Default::default()
                },
            });
        }
        scene.box_colliders = vec![
            BoxCollider {
                object: 1,
                half_extents: [0.5; 3],
                trigger: false,
                body: Some(BoxBody::default()),
            },
            BoxCollider {
                object: 2,
                half_extents: [0.5; 3],
                trigger: false,
                body: None,
            },
        ];
        let catalog = WorldSceneCells::split(&scene, 10.)
            .unwrap()
            .catalog()
            .unwrap();
        let mut play =
            PlaySession::new_with_colliders(&scene, [20., 3., 0.], &scene.box_colliders).unwrap();
        let limit = crate::DistanceLimitJoint {
            a: 1,
            b: 2,
            min_distance: 1.,
            max_distance: 6.,
        };
        play.add_distance_limit(limit).unwrap();
        let root = std::env::temp_dir().join(format!("gana-play-anchors-{}", std::process::id()));
        let store = crate::SaveStore::new(root.clone(), 1).unwrap();
        play.save_game_checkpoint(
            &store,
            "anchor",
            1,
            &crate::WorldChanges::default(),
            &catalog,
        )
        .unwrap();
        play.remove_distance_limit(1, 2).unwrap();
        play.scene.objects[1].transform.position[0] = 7.;
        assert!(play
            .load_game_checkpoint(
                &store,
                "anchor",
                1,
                crate::SaveRecovery::PrimaryOnly,
                &catalog,
                |_, b| Ok(b.to_vec())
            )
            .is_err());
        assert!(play.distance_limit_diagnostics().is_empty());
        play.scene.objects[1].transform.position[0] = 5.;
        play.load_game_checkpoint(
            &store,
            "anchor",
            1,
            crate::SaveRecovery::PrimaryOnly,
            &catalog,
            |_, b| Ok(b.to_vec()),
        )
        .unwrap();
        assert_eq!(play.distance_limit_diagnostics()[0].joint, limit);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn play_checkpoint_restores_cinematic_events_and_scene_binding() {
        use crate::{
            CameraInterpolation, CameraKey, CameraSequence, CinematicTimeline, TimelineEvent,
        };
        use gana_core::{Rotation, WorldSceneCells};
        let camera = CameraSequence::new(
            vec![CameraKey {
                time: 0.,
                position: [1., 2., 3.],
                rotation: Rotation::default(),
                vertical_fov: 60.,
            }],
            CameraInterpolation::Linear,
        )
        .unwrap();
        let timeline = CinematicTimeline::new(
            camera,
            vec![
                TimelineEvent {
                    time: 0.,
                    name: "start".into(),
                },
                TimelineEvent {
                    time: 2. / 60.,
                    name: "next".into(),
                },
            ],
            1.,
        )
        .unwrap();
        let scene = Scene {
            cinematic_timeline: Some(timeline.encode().unwrap()),
            ..Default::default()
        };
        let catalog = WorldSceneCells::split(&scene, 10.)
            .unwrap()
            .catalog()
            .unwrap();
        let root = std::env::temp_dir().join(format!("gana-play-cinematic-{}", std::process::id()));
        let store = crate::SaveStore::new(root.clone(), 1).unwrap();
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        play.start_scene_cinematic(true).unwrap();
        play.advance(1. / 60.).unwrap();
        play.save_game_checkpoint(
            &store,
            "scene",
            1,
            &crate::WorldChanges::default(),
            &catalog,
        )
        .unwrap();
        play.advance(1. / 60.).unwrap();
        play.stop_cinematic();
        play.load_game_checkpoint(
            &store,
            "scene",
            1,
            crate::SaveRecovery::PrimaryOnly,
            &catalog,
            |_, b| Ok(b.to_vec()),
        )
        .unwrap();
        let active = play.cinematic.as_ref().unwrap();
        assert!(Arc::ptr_eq(
            &active.timeline,
            play.scene_cinematic.as_ref().unwrap()
        ));
        assert!(active.player.looping);
        assert_eq!(play.drain_cinematic_events()[0].name, "start");
        play.advance(1. / 60.).unwrap();
        assert_eq!(play.drain_cinematic_events()[0].name, "next");
        play.start_cinematic(timeline, false);
        play.set_cinematic_playing(false).unwrap();
        play.seek_cinematic(0.4).unwrap();
        play.save_game_checkpoint(
            &store,
            "custom",
            1,
            &crate::WorldChanges::default(),
            &catalog,
        )
        .unwrap();
        play.stop_cinematic();
        play.load_game_checkpoint(
            &store,
            "custom",
            1,
            crate::SaveRecovery::PrimaryOnly,
            &catalog,
            |_, b| Ok(b.to_vec()),
        )
        .unwrap();
        let active = play.cinematic.as_ref().unwrap();
        assert!(!active.player.playing && !active.player.looping);
        assert_eq!(active.player.time(), 0.4);
        assert!(!Arc::ptr_eq(
            &active.timeline,
            play.scene_cinematic.as_ref().unwrap()
        ));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn origin_checkpoint_restores_frame_and_dynamic_state_atomically() {
        use gana_core::{
            BoxBody, BoxCollider, SceneObject, Transform, WorldOrigin, WorldSceneCells,
        };
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Box".into(),
                transform: Transform::default(),
            }],
            ..Default::default()
        };
        let catalog = WorldSceneCells::split(&scene, 10.)
            .unwrap()
            .catalog()
            .unwrap();
        let root =
            std::env::temp_dir().join(format!("gana-origin-checkpoint-{}", std::process::id()));
        let store = crate::SaveStore::new(root.clone(), 1).unwrap();
        let collider = BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        };
        let mut play = PlaySession::new_with_colliders(&scene, [3., 3., 0.], &[collider]).unwrap();
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        play.set_box_velocity(1, [2., 3., 4.]).unwrap();
        play.advance(1. / 60.).unwrap();
        let saved_body = *play.dynamics.as_ref().unwrap().body(1).unwrap();
        let saved_character = play.character.clone();
        let saved_origin = origin;
        play.save_game_checkpoint_with_origin(
            &store,
            "origin",
            7,
            &crate::WorldChanges::default(),
            &catalog,
            origin,
        )
        .unwrap();
        play.rebase_origin(&mut origin, [5000., 0., 0.]).unwrap();
        play.advance(1. / 60.).unwrap();
        let before = play.character.clone();
        let before_origin = origin;
        assert!(play
            .load_game_checkpoint_with_origin(
                &store,
                "origin",
                8,
                crate::SaveRecovery::PrimaryOnly,
                &catalog,
                CheckpointFrame::new(&mut origin),
                |_, b| Ok(b.to_vec())
            )
            .is_err());
        assert_eq!(play.character, before);
        assert_eq!(origin, before_origin);
        play.load_game_checkpoint_with_origin(
            &store,
            "origin",
            7,
            crate::SaveRecovery::PrimaryOnly,
            &catalog,
            CheckpointFrame::new(&mut origin),
            |_, b| Ok(b.to_vec()),
        )
        .unwrap();
        assert_eq!(origin, saved_origin);
        assert_eq!(play.character, saved_character);
        assert_eq!(play.dynamics.as_ref().unwrap().body(1), Some(&saved_body));
        assert_eq!(
            play.scene.objects[0].transform.position,
            saved_body.position
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn origin_checkpoint_loads_nonzero_frames_and_rejects_invalid_envelopes() {
        use gana_core::{SceneObject, WorldOrigin, WorldSceneCells};
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Anchor".into(),
                transform: Default::default(),
            }],
            ..Default::default()
        };
        let catalog = WorldSceneCells::split(&scene, 10.)
            .unwrap()
            .catalog()
            .unwrap();
        let root = std::env::temp_dir().join(format!("gana-origin-nonzero-{}", std::process::id()));
        let store = crate::SaveStore::new(root.clone(), 1).unwrap();
        let mut play = PlaySession::new(&scene, [4., 2., 0.]).unwrap();
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        play.rebase_origin(&mut origin, [5000., 0., 0.]).unwrap();
        let saved_origin = origin;
        let saved_position = play.character.position;
        let world_position = origin.to_world(saved_position).unwrap();
        play.save_game_checkpoint_with_origin(
            &store,
            "origin",
            7,
            &crate::WorldChanges::default(),
            &catalog,
            origin,
        )
        .unwrap();
        let (_, payload) = store.load("origin").unwrap();
        let mut invalid = payload.clone();
        invalid.extend_from_slice(b"extra");
        store.save("invalid", &invalid).unwrap();
        play.rebase_origin(&mut origin, [0.; 3]).unwrap();
        let before_origin = origin;
        let before_position = play.character.position;
        for slot in ["invalid", "origin"] {
            let mut incompatible = WorldOrigin::new(512., 2048.).unwrap();
            let frame_origin = if slot == "invalid" {
                &mut origin
            } else {
                &mut incompatible
            };
            assert!(play
                .load_game_checkpoint_with_origin(
                    &store,
                    slot,
                    7,
                    crate::SaveRecovery::PrimaryOnly,
                    &catalog,
                    CheckpointFrame::new(frame_origin),
                    |_, b| Ok(b.to_vec())
                )
                .is_err());
        }
        assert_eq!(origin, before_origin);
        assert_eq!(play.character.position, before_position);
        play.load_game_checkpoint_with_origin(
            &store,
            "origin",
            7,
            crate::SaveRecovery::PrimaryOnly,
            &catalog,
            CheckpointFrame::new(&mut origin),
            |_, b| Ok(b.to_vec()),
        )
        .unwrap();
        assert_eq!(origin, saved_origin);
        assert_eq!(play.character.position, saved_position);
        assert_eq!(
            origin.to_world(play.character.position).unwrap(),
            world_position
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn origin_checkpoint_requires_effect_coordination_when_changing_frames() {
        use gana_core::{SceneObject, WorldOrigin, WorldSceneCells};
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Emitter".into(),
                transform: Default::default(),
            }],
            particle_emitters: vec![gana_core::SceneParticleEmitter {
                object: 1,
                seed: 0,
                autostart: true,
                settings: Default::default(),
            }],
            audio_clips: vec![gana_core::SceneAudioClip {
                id: 2,
                clip: gana_core::AudioClip::new(8_000, 1, vec![0.5; 64]).unwrap(),
            }],
            audio_emitters: vec![gana_core::AudioEmitter {
                object: 1,
                clip: 2,
                looping: true,
                ..Default::default()
            }],
            audio_zones: vec![gana_core::SceneAudioZone {
                object: 1,
                inner_radius: 1.,
                outer_radius: 20.,
                wet: 0.3,
                feedback: 0.2,
            }],
            ..Default::default()
        };
        let catalog = WorldSceneCells::split(&scene, 10.)
            .unwrap()
            .catalog()
            .unwrap();
        let root = std::env::temp_dir().join(format!("gana-origin-effects-{}", std::process::id()));
        let store = crate::SaveStore::new(root.clone(), 1).unwrap();
        let mut play = PlaySession::new(&scene, [3., 3., 0.]).unwrap();
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        let mut particles = crate::SceneParticles::new(&scene).unwrap();
        particles.advance(&scene, 0.5).unwrap();
        let mut audio = crate::SceneAudio::new(&scene, 8_000).unwrap();
        let mut motion = crate::ListenerMotion::default();
        motion.sample([3., 0., 0.], 0.1);
        play.save_game_checkpoint_with_origin(
            &store,
            "origin",
            7,
            &crate::WorldChanges::default(),
            &catalog,
            origin,
        )
        .unwrap();
        play.rebase_origin_with_effects(
            &mut origin,
            [5000., 0., 0.],
            Some(&mut particles),
            Some(&mut audio),
            Some(&mut motion),
        )
        .unwrap();
        let before = origin;
        assert!(play
            .load_game_checkpoint_with_origin(
                &store,
                "origin",
                7,
                crate::SaveRecovery::PrimaryOnly,
                &catalog,
                CheckpointFrame::new(&mut origin),
                |_, b| Ok(b.to_vec())
            )
            .is_err());
        assert_eq!(origin, before);
        let mut frame = CheckpointFrame::new(&mut origin);
        frame.particles = Some(&mut particles);
        frame.audio = Some(&mut audio);
        frame.listener_motion = Some(&mut motion);
        play.load_game_checkpoint_with_origin(
            &store,
            "origin",
            7,
            crate::SaveRecovery::PrimaryOnly,
            &catalog,
            frame,
            |_, b| Ok(b.to_vec()),
        )
        .unwrap();
        assert_eq!(origin.position(), [0.; 3]);
        assert_eq!(motion.sample([4., 0., 0.], 0.1), [10., 0., 0.]);
        let mut samples = [0.; 16];
        audio.render(&mut samples).unwrap();
        assert!(samples.iter().any(|v| *v != 0.));
        let mut instances = Vec::new();
        particles.instances(&mut instances);
        assert!(!instances.is_empty());
        assert!(instances.iter().all(|p| p.position[0].abs() < 100.));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn play_checkpoint_restores_dynamic_bodies_and_rejects_topology_mismatch() {
        use gana_core::{BoxBody, BoxCollider, SceneObject, Transform, WorldSceneCells};
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Box".into(),
                transform: Transform::default(),
            }],
            ..Default::default()
        };
        let catalog = WorldSceneCells::split(&scene, 10.)
            .unwrap()
            .catalog()
            .unwrap();
        let root = std::env::temp_dir().join(format!("gana-play-simple-{}", std::process::id()));
        let store = crate::SaveStore::new(root.clone(), 1).unwrap();
        let mut play = PlaySession::new(&scene, [0., 3., 0.]).unwrap();
        let position = play.character.position;
        play.save_game_checkpoint(
            &store,
            "simple",
            1,
            &crate::WorldChanges::default(),
            &catalog,
        )
        .unwrap();
        let (_, bytes) = store.load("simple").unwrap();
        let text = String::from_utf8(bytes).unwrap();
        let (header, rest) = text.split_once('\n').unwrap();
        assert_eq!(header, "gana-play-checkpoint 2");
        let (player, mut sections) = rest.split_once('\n').unwrap();
        let mut legacy = format!("gana-play-checkpoint 1\n{player}\n");
        for label in ["game", "graph-definition", "graph-state", "locale"] {
            let section = crate::save_game::session_section(&mut sections, label).unwrap();
            use std::fmt::Write as _;
            writeln!(&mut legacy, "{label} {}", section.len()).unwrap();
            legacy.push_str(section);
        }
        store.save("legacy", legacy.as_bytes()).unwrap();
        play.advance(1. / 60.).unwrap();
        play.load_game_checkpoint(
            &store,
            "legacy",
            1,
            crate::SaveRecovery::PrimaryOnly,
            &catalog,
            |_, b| Ok(b.to_vec()),
        )
        .unwrap();
        assert_eq!(play.character.position, position);
        let collider = BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        };
        let mut dynamic =
            PlaySession::new_with_colliders(&scene, [3., 3., 0.], &[collider]).unwrap();
        dynamic.set_box_velocity(1, [2., 3., 4.]).unwrap();
        dynamic.set_box_solver_iterations(8).unwrap();
        dynamic.set_continuous_box_pairs(true).unwrap();
        dynamic.advance(1. / 60.).unwrap();
        let body = *dynamic.dynamics.as_ref().unwrap().body(1).unwrap();
        dynamic
            .save_game_checkpoint(
                &store,
                "dynamic",
                1,
                &crate::WorldChanges::default(),
                &catalog,
            )
            .unwrap();
        dynamic.apply_box_impulse(1, [5., 0., 0.]).unwrap();
        dynamic.advance(1. / 60.).unwrap();
        assert!(dynamic
            .load_game_checkpoint(
                &store,
                "simple",
                1,
                crate::SaveRecovery::PrimaryOnly,
                &catalog,
                |_, b| Ok(b.to_vec())
            )
            .is_err());
        dynamic
            .load_game_checkpoint(
                &store,
                "dynamic",
                1,
                crate::SaveRecovery::PrimaryOnly,
                &catalog,
                |_, b| Ok(b.to_vec()),
            )
            .unwrap();
        assert_eq!(dynamic.dynamics.as_ref().unwrap().body(1), Some(&body));
        assert_eq!(dynamic.scene.objects[0].transform.position, body.position);
        assert_eq!(dynamic.dynamics.as_ref().unwrap().solver_iterations(), 8);
        assert!(dynamic
            .dynamics
            .as_ref()
            .unwrap()
            .continuous_pairs_enabled());
        assert!(play
            .load_game_checkpoint(
                &store,
                "dynamic",
                1,
                crate::SaveRecovery::PrimaryOnly,
                &catalog,
                |_, b| Ok(b.to_vec())
            )
            .is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn play_checkpoint_restores_player_graph_and_behavior_as_one_unit() {
        use crate::{
            BehaviorDocument, BehaviorMachineDocument, BehaviorNode, DataLink, ExecLink, ExecPort,
            GraphNode, MachineDocumentState, NodeKind, SceneBehaviorDocument, SimulationLodConfig,
        };
        use gana_core::{SceneObject, Transform, WorldSceneCells};
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Actor".into(),
                transform: Transform::default(),
            }],
            ..Default::default()
        };
        let catalog = WorldSceneCells::split(&scene, 10.)
            .unwrap()
            .catalog()
            .unwrap();
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::Tick,
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::TickCount,
                },
                GraphNode {
                    id: 3,
                    kind: NodeKind::SetNumber(0),
                },
            ],
            exec: vec![ExecLink {
                from: 1,
                port: ExecPort::Next,
                to: 3,
            }],
            data: vec![DataLink {
                from: 2,
                to: 3,
                input: 0,
            }],
        };
        let mut behaviors = SceneBehaviorDocument::default();
        behaviors
            .set(
                1,
                BehaviorMachineDocument::new(
                    vec![MachineDocumentState {
                        name: "idle".into(),
                        behavior: BehaviorDocument::new(vec![BehaviorNode::Action("wait".into())])
                            .unwrap(),
                    }],
                    vec![],
                    0,
                )
                .unwrap(),
            )
            .unwrap();
        let mut play = PlaySession::new(&scene, [1., 3., 2.]).unwrap();
        play.attach_graph(&graph).unwrap();
        play.attach_scene_behaviors(&behaviors, SimulationLodConfig::default(), 16)
            .unwrap();
        play.set_view_direction(0.5, 0.2).unwrap();
        play.advance(2. / 60.).unwrap();
        let character = play.character.clone();
        let state = play.graph_state().unwrap().clone();
        let tick = play.clock.tick();
        let root =
            std::env::temp_dir().join(format!("gana-play-checkpoint-{}", std::process::id()));
        let store = crate::SaveStore::new(root.clone(), 1).unwrap();
        play.save_game_checkpoint(
            &store,
            "slot",
            42,
            &crate::WorldChanges::default(),
            &catalog,
        )
        .unwrap();
        play.advance(2. / 60.).unwrap();
        let before = play.graph_state().unwrap().clone();
        assert!(play
            .load_game_checkpoint(
                &store,
                "slot",
                43,
                crate::SaveRecovery::PrimaryOnly,
                &catalog,
                |_, b| Ok(b.to_vec())
            )
            .is_err());
        assert_eq!(play.graph_state().unwrap(), &before);
        let (_, bytes) = store.load("slot").unwrap();
        let malformed = String::from_utf8(bytes).unwrap().replace(
            "gana-play-checkpoint 2\nplayer ",
            "gana-play-checkpoint 2\nplayer ffffffff ",
        );
        store.save("malformed", malformed.as_bytes()).unwrap();
        assert!(play
            .load_game_checkpoint(
                &store,
                "malformed",
                42,
                crate::SaveRecovery::PrimaryOnly,
                &catalog,
                |_, b| Ok(b.to_vec())
            )
            .is_err());
        assert_eq!(play.graph_state().unwrap(), &before);
        let mut different = graph.clone();
        different.nodes[1].kind = NodeKind::Number(4.);
        play.attach_graph(&different).unwrap();
        assert!(play
            .load_game_checkpoint(
                &store,
                "slot",
                42,
                crate::SaveRecovery::PrimaryOnly,
                &catalog,
                |_, b| Ok(b.to_vec())
            )
            .is_err());
        play.attach_graph(&graph).unwrap();
        let loaded = play
            .load_game_checkpoint(
                &store,
                "slot",
                42,
                crate::SaveRecovery::PrimaryOnly,
                &catalog,
                |_, b| Ok(b.to_vec()),
            )
            .unwrap();
        assert_eq!(loaded.source, crate::SaveSource::Primary);
        assert_eq!(play.character, character);
        assert_eq!(play.graph_state().unwrap(), &state);
        assert_eq!(play.clock.tick(), tick);
        assert_eq!(play.view_yaw, Some(0.5));
        assert_eq!(
            play.scene_behaviors()
                .unwrap()
                .mailbox()
                .pending_actions()
                .count(),
            1
        );
        play.advance(1. / 60.).unwrap();
        assert_eq!(play.clock.tick(), tick + 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn play_graph_runs_on_fixed_ticks_and_rejects_invalid_replacement() {
        use crate::{DataLink, ExecLink, ExecPort, GraphNode, NodeKind};
        let graph = Graph {
            nodes: [
                (1, NodeKind::Tick),
                (2, NodeKind::GetNumber(0)),
                (3, NodeKind::Number(1.)),
                (4, NodeKind::Add),
                (5, NodeKind::SetNumber(0)),
                (6, NodeKind::Emit(7)),
            ]
            .into_iter()
            .map(|(id, kind)| GraphNode { id, kind })
            .collect(),
            exec: vec![
                ExecLink {
                    from: 1,
                    port: ExecPort::Next,
                    to: 5,
                },
                ExecLink {
                    from: 5,
                    port: ExecPort::Next,
                    to: 6,
                },
            ],
            data: vec![
                DataLink {
                    from: 2,
                    to: 4,
                    input: 0,
                },
                DataLink {
                    from: 3,
                    to: 4,
                    input: 1,
                },
                DataLink {
                    from: 4,
                    to: 5,
                    input: 0,
                },
            ],
        };
        let mut play = PlaySession::new(&Scene::default(), [0., 2., 0.]).unwrap();
        play.attach_graph(&graph).unwrap();
        let mut invalid = graph.clone();
        invalid.data.pop();
        assert!(play.attach_graph(&invalid).is_err());
        play.advance(2. / 60.).unwrap();
        assert_eq!(play.graph_state().unwrap().number(0), Some(2.));
        assert_eq!(play.drain_graph_signals(), vec![7, 7]);
        play.set_paused(true);
        play.step_once().unwrap();
        assert_eq!(play.graph_state().unwrap().number(0), Some(3.));
        assert_eq!(play.drain_graph_signals(), vec![7]);
    }

    #[test]
    fn buoyant_box_rises_in_water_only_when_enabled() {
        use gana_core::{BoxBody, BoxCollider, MeshAsset, SceneObject, Transform};
        let mut scene = Scene::default();
        let water = scene
            .add_asset(MeshAsset::new("Water".into(), gana_core::water_mesh().unwrap()).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(water),
            material: None,
            name: "Water".into(),
            transform: Transform {
                scale: [10., 10., 10.],
                ..Default::default()
            },
        });
        scene.objects.push(SceneObject {
            id: 2,
            parent: None,
            mesh: None,
            material: None,
            name: "Box".into(),
            transform: Transform {
                position: [0., -1., 0.],
                ..Default::default()
            },
        });
        let collider = BoxCollider {
            object: 2,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        };
        let mut play = PlaySession::new_with_colliders(&scene, [20., 1., 0.], &[collider]).unwrap();
        assert!(play
            .set_body_buoyancy(
                2,
                Some(crate::Buoyancy {
                    density_ratio: f32::NAN,
                    drag: 0.
                })
            )
            .is_err());
        play.set_body_buoyancy(
            2,
            Some(crate::Buoyancy {
                density_ratio: 2.,
                drag: 0.,
            }),
        )
        .unwrap();
        play.advance(1. / 60.).unwrap();
        assert!(play.scene().objects[1].transform.position[1] > -1.);
        let rising = play.dynamics.as_ref().unwrap().body(2).unwrap().velocity[1];
        play.set_body_buoyancy(2, None).unwrap();
        play.advance(1. / 60.).unwrap();
        let next = play.dynamics.as_ref().unwrap().body(2).unwrap().velocity[1];
        assert!((rising - next - 20. / 60.).abs() < 1e-5);
    }

    #[test]
    fn buoyancy_handles_boxes_crossing_water_bottom() {
        use gana_core::{BoxBody, BoxCollider, MeshAsset, SceneObject, WaterWaves};
        let mut scene = Scene::default();
        let water = scene
            .add_asset(MeshAsset::new("Water".into(), gana_core::water_mesh().unwrap()).unwrap())
            .unwrap();
        for (id, mesh, position) in [(1, Some(water), [0.; 3]), (2, None, [0., -1., 0.])] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh,
                material: None,
                name: "Object".into(),
                transform: gana_core::Transform {
                    position,
                    ..Default::default()
                },
            });
        }
        let collider = BoxCollider {
            object: 2,
            half_extents: [0.25, 0.75, 0.25],
            trigger: false,
            body: Some(BoxBody {
                buoyancy: Some(gana_core::Buoyancy {
                    density_ratio: 3.,
                    drag: 0.,
                }),
                ..Default::default()
            }),
        };
        let mut play = PlaySession::new_with_colliders(&scene, [10., 1., 0.], &[collider]).unwrap();
        play.set_water_waves(WaterWaves::new(vec![]).unwrap());
        play.advance(1. / 60.).unwrap();
        assert!(play.scene.objects[1].transform.position[1] > -1.);
    }

    #[test]
    fn play_initializes_buoyancy_from_scene_body() {
        use gana_core::{BoxBody, BoxCollider, SceneObject};
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Box".into(),
            transform: Default::default(),
        });
        let collider = BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody {
                buoyancy: Some(Default::default()),
                ..Default::default()
            }),
        };
        let play = PlaySession::new_with_colliders(&scene, [10., 1., 0.], &[collider]).unwrap();
        assert!(play.dynamics.as_ref().unwrap().has_buoyancy());
    }

    #[test]
    fn moving_water_uses_live_transforms() {
        use gana_core::{BoxBody, BoxCollider, MeshAsset, SceneObject};
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Water".into(), gana_core::water_mesh().unwrap()).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Moving water".into(),
            transform: gana_core::Transform {
                position: [0., 3., 0.],
                ..Default::default()
            },
        });
        let collider = BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        };
        let mut play = PlaySession::new_with_colliders(&scene, [10., 1., 0.], &[collider]).unwrap();
        assert!(play.water_index.is_none());
        let before = play.water_at([0., 2.5, 0.]).unwrap().unwrap().surface[1];
        play.advance(1. / 60.).unwrap();
        let after = play.water_at([0., 2.5, 0.]).unwrap().unwrap().surface[1];
        assert!(after < before);
    }

    #[test]
    fn play_uses_scene_water_waves() {
        let scene = Scene {
            water_waves: gana_core::WaterWaves::new(vec![]).unwrap(),
            ..Default::default()
        };
        let play = PlaySession::new(&scene, [0.; 3]).unwrap();
        assert_eq!(play.water_waves(), &scene.water_waves);
    }

    #[test]
    fn water_follows_successful_simulation_ticks_and_pause_steps() {
        use gana_core::{MeshAsset, SceneObject, WaterWave, WaterWaves};
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Water".into(), gana_core::water_mesh().unwrap()).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Water".into(),
            transform: Default::default(),
        });
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        play.set_water_waves(
            WaterWaves::new(vec![WaterWave {
                direction: [1., 0.],
                amplitude: 0.1,
                wavelength: 1.,
                speed: 1.,
                phase: 0.,
            }])
            .unwrap(),
        );
        let initial = play.water_at([0., -0.5, 0.]).unwrap().unwrap();
        play.advance(1. / 60.).unwrap();
        assert!((play.water_seconds() - 1. / 60.).abs() < 1e-10);
        assert_ne!(
            play.water_at([0., -0.5, 0.]).unwrap().unwrap().surface,
            initial.surface
        );
        assert!(play.advance(f64::NAN).is_err());
        play.set_paused(true);
        play.advance(1.).unwrap();
        assert!((play.water_seconds() - 1. / 60.).abs() < 1e-10);
        play.step_once().unwrap();
        assert!((play.water_seconds() - 2. / 60.).abs() < 1e-10);
        play.set_paused(false);
        play.advance(1. / 60.).unwrap();
        assert!((play.water_seconds() - 3. / 60.).abs() < 1e-10);
    }

    #[test]
    fn session_pauses_steps_and_isolates_scene() {
        let mut scene = Scene::default();
        let mut play = PlaySession::new(&scene, [0., 1., 0.]).unwrap();
        scene.objects.clear();
        play.input().bind(1, Action::Right);
        play.input().set_key(1, true);
        play.advance(1. / 60.).unwrap();
        assert!(play.character().position[0] > 0.);
        play.set_paused(true);
        let before = play.character().position;
        assert_eq!(play.advance(1.).unwrap().steps, 0);
        assert_eq!(play.character().position, before);
        play.input().set_key(1, true);
        play.step_once().unwrap();
        assert!(play.character().position[0] > before[0]);
        play.set_paused(false);
        assert!(play.step_once().is_err());
    }

    #[test]
    fn play_session_consumes_device_input_and_disconnects_cleanly() {
        let mut play = PlaySession::new(&Scene::default(), [0., 1., 0.]).unwrap();
        play.input().bind_button(3, 1, Action::Right);
        play.input().set_button(3, 1, true);
        play.advance(1. / 60.).unwrap();
        assert!(play.character().position[0] > 0.);
        play.input().remove_device(3);
        let before_x = play.character().position[0];
        play.advance(1. / 60.).unwrap();
        assert_eq!(play.character().position[0], before_x);
    }

    #[test]
    fn play_session_consumes_analog_stick_and_clears_it_on_disconnect() {
        let mut play = PlaySession::new(&Scene::default(), [0., 1., 0.]).unwrap();
        play.input().set_stick(5, [0.5, 0.], 0.2).unwrap();
        play.advance(1. / 60.).unwrap();
        assert!(play.character().position[0] > 0.);
        play.input().remove_device(5);
        let before_x = play.character().position[0];
        play.advance(1. / 60.).unwrap();
        assert_eq!(play.character().position[0], before_x);
    }

    #[test]
    fn play_session_keeps_other_controller_input_after_disconnect() {
        let mut play = PlaySession::new(&Scene::default(), [0., 1., 0.]).unwrap();
        play.input().bind_button(4, 1, Action::Right);
        play.input().bind_button(9, 1, Action::Right);
        play.input().set_button(4, 1, true);
        play.input().set_button(9, 1, true);
        play.advance(1. / 60.).unwrap();
        let first_x = play.character().position[0];
        play.input().remove_device(4);
        play.advance(1. / 60.).unwrap();
        let second_x = play.character().position[0];
        assert!(second_x > first_x);
        play.input().remove_device(9);
        play.advance(1. / 60.).unwrap();
        assert_eq!(play.character().position[0], second_x);
    }

    #[test]
    fn view_relative_input_follows_camera_heading() {
        let mut play = PlaySession::new(&Scene::default(), [0.; 3]).unwrap();
        play.input().bind(1, Action::Forward);
        play.input().set_key(1, true);
        play.set_view_yaw(std::f32::consts::FRAC_PI_2).unwrap();
        play.advance(1. / 60.).unwrap();
        assert!(play.character().position[0] > 0.08);
        assert!(play.character().position[2].abs() < 0.001);
        assert!(play.set_view_yaw(f32::NAN).is_err());
    }

    #[test]
    fn play_session_uses_supplied_box_colliders() {
        use gana_core::{SceneObject, Transform};
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Wall".into(),
            transform: Transform {
                position: [2., 1., 0.],
                ..Default::default()
            },
        });
        let mut play = PlaySession::new_with_colliders(
            &scene,
            [0., 0., 0.],
            &[BoxCollider {
                object: 1,
                half_extents: [0.5, 2., 2.],
                trigger: false,
                body: None,
            }],
        )
        .unwrap();
        play.input().bind(1, Action::Right);
        play.input().set_key(1, true);
        for _ in 0..30 {
            play.advance(1. / 60.).unwrap();
        }
        assert!(play.character().position[0] <= 1.251);
    }

    #[test]
    fn play_session_honors_authored_static_box_filters() {
        use gana_core::{BoxBody, BoxCollisionFilter, SceneObject, Transform};
        let mut scene = Scene::default();
        for (id, y) in [(1, 1.), (2, 0.)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: id.to_string(),
                transform: Transform {
                    position: [0., y, 0.],
                    ..Default::default()
                },
            });
            scene.box_colliders.push(BoxCollider {
                object: id,
                half_extents: [0.5; 3],
                trigger: false,
                body: (id == 1).then(BoxBody::default),
            });
        }
        for filtered in [false, true] {
            let mut authored = scene.clone();
            if filtered {
                authored
                    .set_box_collision_filter(BoxCollisionFilter {
                        object: 1,
                        membership: 1,
                        mask: 0,
                    })
                    .unwrap();
            }
            let mut play =
                PlaySession::new_with_colliders(&authored, [10., 3., 0.], &authored.box_colliders)
                    .unwrap();
            for _ in 0..20 {
                play.advance(1. / 60.).unwrap();
            }
            let y = play.scene().objects[0].transform.position[1];
            if filtered {
                assert!(y < 0.8, "filtered body remained at {y}");
            } else {
                assert!(y >= 0.99, "solid body fell to {y}");
            }
        }
    }

    #[test]
    fn play_moves_dynamic_boxes_without_changing_editor_scene() {
        use gana_core::{BoxBody, SceneObject, Transform};
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Box".into(),
            transform: Transform {
                position: [0., 3., 0.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        });
        let mut play =
            PlaySession::new_with_colliders(&scene, [10., 0., 0.], &scene.box_colliders).unwrap();
        play.advance(1. / 60.).unwrap();
        assert!(play.scene().objects[0].transform.position[1] < 3.);
        assert_eq!(scene.objects[0].transform.position[1], 3.);
        play.set_paused(true);
        let y = play.scene().objects[0].transform.position[1];
        play.step_once().unwrap();
        assert!(play.scene().objects[0].transform.position[1] < y);
    }

    #[test]
    fn character_queries_moving_dynamic_boxes() {
        use gana_core::{BoxBody, SceneObject, Transform};
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Box".into(),
            transform: Transform {
                position: [0.76, 0.8, 0.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        });
        let mut play =
            PlaySession::new_with_colliders(&scene, [0.; 3], &scene.box_colliders).unwrap();
        play.input().bind(1, Action::Right);
        play.input().set_key(1, true);
        play.advance(1. / 60.).unwrap();
        assert!(play.character().position[0] <= 0.011);
    }

    #[test]
    fn trigger_path_preserves_exit_and_reentry_within_a_tick() {
        use gana_core::{SceneObject, Transform};
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Zone".into(),
            transform: Transform::default(),
        });
        let mut world = CollisionWorld::default();
        world
            .sync(
                &scene,
                &[BoxCollider {
                    object: 1,
                    half_extents: [0.5; 3],
                    trigger: true,
                    body: None,
                }],
            )
            .unwrap();
        let previous = HashSet::from([(1, PLAYER_TRIGGER_ID)]);
        let next = HashSet::new();
        let mut events = Vec::new();
        PlaySession::append_trigger_crossings(
            &world,
            PLAYER_TRIGGER_ID,
            [0.1; 3],
            &[
                ([0., 0., 0.], [2., 0., 0.]),
                ([2., 0., 0.], [0., 0., 0.]),
                ([0., 0., 0.], [2., 0., 0.]),
            ],
            &previous,
            &next,
            &mut events,
        )
        .unwrap();
        assert_eq!(
            events.iter().map(|e| e.entered).collect::<Vec<_>>(),
            vec![false, true, false]
        );
    }

    #[test]
    fn play_impulses_use_continuous_collisions_without_changing_authoring_scene() {
        use gana_core::{BoxBody, SceneObject, Transform};
        let mut scene = Scene {
            continuous_box_collisions: true,
            ..Default::default()
        };
        for (id, x) in [(1, -1.5), (2, 1.5)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Body {id}"),
                transform: Transform {
                    position: [x, 0., 0.],
                    ..Default::default()
                },
            });
            scene.box_colliders.push(BoxCollider {
                object: id,
                half_extents: [0.5; 3],
                trigger: false,
                body: Some(BoxBody {
                    restitution: 1.,
                    ..Default::default()
                }),
            });
        }
        let mut play =
            PlaySession::new_with_colliders(&scene, [20., 0., 0.], &scene.box_colliders).unwrap();
        play.set_box_velocity(1, [200., 0., 0.]).unwrap();
        play.apply_box_impulse(2, [-200., 0., 0.]).unwrap();
        assert!(play.apply_box_impulse(99, [1.; 3]).is_err());
        play.set_paused(true);
        play.step_once().unwrap();
        let dynamics = play.dynamics.as_ref().unwrap();
        assert!(dynamics.body(1).unwrap().velocity[0] < 0.);
        assert!(dynamics.body(2).unwrap().velocity[0] > 0.);
        assert_eq!(scene.objects[0].transform.position[0], -1.5);
    }

    #[test]
    fn play_respects_saved_continuous_box_setting() {
        use gana_core::{BoxBody, SceneObject, Transform};
        let mut scene = Scene {
            continuous_box_collisions: true,
            ..Default::default()
        };
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Body".into(),
            transform: Transform::default(),
        });
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        });
        let scene =
            gana_core::scene_io::decode(&gana_core::scene_io::encode(&scene).unwrap()).unwrap();
        let mut play =
            PlaySession::new_with_colliders(&scene, [10., 0., 0.], &scene.box_colliders).unwrap();
        assert!(play.dynamics.as_ref().unwrap().continuous_pairs_enabled());
        play.set_continuous_box_pairs(false).unwrap();
        assert!(!play.dynamics.as_ref().unwrap().continuous_pairs_enabled());
    }

    #[test]
    fn fast_dynamic_boxes_cross_triggers_unless_blocked() {
        use gana_core::{BoxBody, SceneObject, Transform};
        for blocked in [false, true] {
            let mut scene = Scene::default();
            for (id, y) in [(1, 1.35), (2, 1.5), (3, 1.42)] {
                scene.objects.push(SceneObject {
                    id,
                    parent: None,
                    mesh: None,
                    material: None,
                    name: format!("Box {id}"),
                    transform: Transform {
                        position: [0., y, 0.],
                        ..Default::default()
                    },
                });
            }
            scene.box_colliders = vec![
                BoxCollider {
                    object: 1,
                    half_extents: [1., 0.01, 1.],
                    trigger: true,
                    body: None,
                },
                BoxCollider {
                    object: 2,
                    half_extents: [0.02; 3],
                    trigger: false,
                    body: Some(BoxBody::default()),
                },
            ];
            if blocked {
                scene.box_colliders.push(BoxCollider {
                    object: 3,
                    half_extents: [1., 0.01, 1.],
                    trigger: false,
                    body: None,
                });
            }
            let mut play =
                PlaySession::new_with_colliders(&scene, [10., 0., 0.], &scene.box_colliders)
                    .unwrap();
            play.dynamics
                .as_mut()
                .unwrap()
                .set_gravity([0., -1000., 0.])
                .unwrap();
            play.set_paused(true);
            play.step_once().unwrap();
            let events = play.drain_trigger_events();
            if blocked {
                assert!(events.is_empty(), "{events:?}");
            } else {
                assert_eq!(
                    events,
                    vec![
                        TriggerEvent {
                            trigger: 1,
                            other: 2,
                            entered: true
                        },
                        TriggerEvent {
                            trigger: 1,
                            other: 2,
                            entered: false
                        },
                    ]
                );
            }
        }
    }

    #[test]
    fn fast_player_crossings_emit_enter_then_exit_in_one_tick() {
        use gana_core::{SceneObject, Transform};
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Thin zone".into(),
            transform: Transform {
                position: [0.8, 0.8, 0.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [0.02, 1., 1.],
            trigger: true,
            body: None,
        });
        let mut play =
            PlaySession::new_with_colliders(&scene, [0.; 3], &scene.box_colliders).unwrap();
        play.character.config.speed = 100.;
        play.input().bind(1, crate::Action::Right);
        play.input().set_key(1, true);
        play.advance(1. / 60.).unwrap();
        assert_eq!(
            play.drain_trigger_events(),
            vec![
                TriggerEvent {
                    trigger: 1,
                    other: PLAYER_TRIGGER_ID,
                    entered: true
                },
                TriggerEvent {
                    trigger: 1,
                    other: PLAYER_TRIGGER_ID,
                    entered: false
                },
            ]
        );
        play.advance(1. / 60.).unwrap();
        assert!(play.drain_trigger_events().is_empty());
    }

    #[test]
    fn blocked_player_does_not_trigger_a_zone_beyond_the_wall() {
        use gana_core::{SceneObject, Transform};
        let mut scene = Scene::default();
        for (id, x) in [(1, 0.6), (2, 1.2)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Box {id}"),
                transform: Transform {
                    position: [x, 0.8, 0.],
                    ..Default::default()
                },
            });
        }
        scene.box_colliders = vec![
            BoxCollider {
                object: 1,
                half_extents: [0.05, 2., 2.],
                trigger: false,
                body: None,
            },
            BoxCollider {
                object: 2,
                half_extents: [0.05, 2., 2.],
                trigger: true,
                body: None,
            },
        ];
        let mut play =
            PlaySession::new_with_colliders(&scene, [0.; 3], &scene.box_colliders).unwrap();
        play.character.config.speed = 100.;
        play.input().bind(1, crate::Action::Right);
        play.input().set_key(1, true);
        play.advance(1. / 60.).unwrap();
        assert!(play.character.position[0] < 0.3);
        assert!(play.drain_trigger_events().is_empty());
    }

    #[test]
    fn player_enters_and_exits_triggers_without_dynamic_bodies() {
        use gana_core::{SceneObject, Transform};
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Zone".into(),
            transform: Transform {
                position: [1.5, 0.8, 0.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [0.5, 2., 1.],
            trigger: true,
            body: None,
        });
        let mut play =
            PlaySession::new_with_colliders(&scene, [0.; 3], &scene.box_colliders).unwrap();
        assert!(play.drain_trigger_events().is_empty());
        play.input().bind(1, crate::Action::Right);
        play.input().set_key(1, true);
        for _ in 0..60 {
            play.advance(1. / 60.).unwrap();
        }
        assert_eq!(
            play.drain_trigger_events(),
            vec![
                TriggerEvent {
                    trigger: 1,
                    other: PLAYER_TRIGGER_ID,
                    entered: true
                },
                TriggerEvent {
                    trigger: 1,
                    other: PLAYER_TRIGGER_ID,
                    entered: false
                },
            ]
        );
        let mut inside =
            PlaySession::new_with_colliders(&scene, [1.5, 0., 0.], &scene.box_colliders).unwrap();
        assert_eq!(
            inside.drain_trigger_events(),
            vec![TriggerEvent {
                trigger: 1,
                other: PLAYER_TRIGGER_ID,
                entered: true
            },]
        );
        inside.set_paused(true);
        inside.step_once().unwrap();
        assert!(inside.drain_trigger_events().is_empty());
    }

    #[test]
    fn moving_boxes_emit_trigger_enter_and_exit_in_tick_order() {
        use gana_core::{BoxBody, SceneObject, Transform};
        let mut scene = Scene::default();
        for (id, y) in [(1, 1.), (2, 2.)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Box {id}"),
                transform: Transform {
                    position: [0., y, 0.],
                    ..Default::default()
                },
            });
        }
        scene.box_colliders = vec![
            BoxCollider {
                object: 1,
                half_extents: [1., 0.2, 1.],
                trigger: true,
                body: None,
            },
            BoxCollider {
                object: 2,
                half_extents: [0.1; 3],
                trigger: false,
                body: Some(BoxBody::default()),
            },
        ];
        let mut play =
            PlaySession::new_with_colliders(&scene, [10., 0., 0.], &scene.box_colliders).unwrap();
        for _ in 0..60 {
            play.advance(1. / 60.).unwrap();
        }
        assert_eq!(
            play.drain_trigger_events(),
            vec![
                TriggerEvent {
                    trigger: 1,
                    other: 2,
                    entered: true
                },
                TriggerEvent {
                    trigger: 1,
                    other: 2,
                    entered: false
                },
            ]
        );
        assert!(play.drain_trigger_events().is_empty());
    }

    #[test]
    fn character_recovers_from_a_mesh_wall_spawn() {
        use gana_core::{Mesh, MeshAsset, SceneObject, Transform};
        let mut scene = Scene::default();
        let wall = Mesh::new(
            vec![[1., -5., -5.], [1., 5., -5.], [1., -5., 5.], [1., 5., 5.]],
            vec![[0, 1, 2], [2, 1, 3]],
        )
        .unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("Wall".into(), wall).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Wall".into(),
            transform: Transform::default(),
        });
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        play.set_mesh_colliders(&[1]).unwrap();
        let mut character = Character::new([0.9, 0., 0.]).unwrap();
        play.step_character(&mut character, None, crate::InputFrame::default(), 1. / 60.)
            .unwrap();
        assert!(
            (character.position[0] - 0.749).abs() < 0.002,
            "{character:?}"
        );
        assert!(play
            .overlap_box_scene(
                [
                    character.position[0],
                    character.position[1] + 0.8,
                    character.position[2]
                ],
                [0.25, 0.8, 0.25],
                None,
            )
            .unwrap()
            .is_none());
    }

    #[test]
    fn character_steps_onto_mesh_only_with_head_clearance() {
        use gana_core::{Mesh, MeshAsset, SceneObject, Transform};
        for ceiling in [false, true] {
            let mut scene = Scene::default();
            let mut vertices = vec![
                [-5., 0., -5.],
                [-5., 0., 5.],
                [5., 0., -5.],
                [5., 0., 5.],
                [1., 0., -2.],
                [1., 0.3, -2.],
                [1., 0., 2.],
                [1., 0.3, 2.],
                [4., 0.3, -2.],
                [4., 0.3, 2.],
            ];
            let mut faces = vec![
                [0, 1, 2],
                [2, 1, 3],
                [4, 5, 6],
                [6, 5, 7],
                [5, 8, 7],
                [7, 8, 9],
            ];
            if ceiling {
                vertices.extend([
                    [-5., 1.8, -5.],
                    [-5., 1.8, 5.],
                    [5., 1.8, -5.],
                    [5., 1.8, 5.],
                ]);
                faces.extend([[10, 11, 12], [12, 11, 13]]);
            }
            let mesh = scene
                .add_asset(
                    MeshAsset::new("Step".into(), Mesh::new(vertices, faces).unwrap()).unwrap(),
                )
                .unwrap();
            scene.objects.push(SceneObject {
                id: 1,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: "Step".into(),
                transform: Transform::default(),
            });
            let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
            play.set_mesh_colliders(&[1]).unwrap();
            let mut character = Character::new([0., 0.001, 0.]).unwrap();
            for _ in 0..40 {
                play.step_character(
                    &mut character,
                    None,
                    crate::InputFrame {
                        movement: [1., 0.],
                        ..Default::default()
                    },
                    1. / 60.,
                )
                .unwrap();
            }
            if ceiling {
                assert!(character.position[0] < 0.751, "{character:?}");
            } else {
                assert!(
                    character.position[0] > 2. && (character.position[1] - 0.3).abs() < 0.01,
                    "{character:?}"
                );
            }
        }
    }

    #[test]
    fn character_walks_and_jumps_against_registered_meshes() {
        use gana_core::{Mesh, MeshAsset, SceneObject, Transform};
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![
                [-5., 0., -5.],
                [-5., 0., 5.],
                [5., 0., -5.],
                [5., 0., 5.],
                [2., 0., -5.],
                [2., 4., -5.],
                [2., 0., 5.],
                [2., 4., 5.],
                [-5., 2.2, -5.],
                [-5., 2.2, 5.],
                [5., 2.2, -5.],
                [5., 2.2, 5.],
            ],
            vec![
                [0, 1, 2],
                [2, 1, 3],
                [4, 5, 6],
                [6, 5, 7],
                [8, 9, 10],
                [10, 9, 11],
            ],
        )
        .unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("Room".into(), mesh).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Room".into(),
            transform: Transform::default(),
        });
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        play.set_mesh_colliders(&[1]).unwrap();
        let mut character = Character::new([0., 1., 0.]).unwrap();
        for _ in 0..60 {
            play.step_character(&mut character, None, crate::InputFrame::default(), 1. / 60.)
                .unwrap();
        }
        assert!(character.grounded && character.position[1].abs() < 0.01);
        play.step_character(
            &mut character,
            None,
            crate::InputFrame {
                movement: [1., 0.],
                jump_pressed: true,
                interact_pressed: false,
            },
            1. / 60.,
        )
        .unwrap();
        let mut max_height = 0f32;
        for _ in 0..90 {
            play.step_character(
                &mut character,
                None,
                crate::InputFrame {
                    movement: [1., 0.],
                    ..Default::default()
                },
                1. / 60.,
            )
            .unwrap();
            max_height = max_height.max(character.position[1]);
        }
        assert!(max_height > 0.3 && max_height <= 0.601, "{max_height}");
        assert!(
            character.grounded && character.position[0] <= 1.751,
            "{character:?}"
        );
    }

    #[test]
    fn dynamic_boxes_and_scene_sweeps_use_registered_meshes() {
        use gana_core::{BoxBody, Mesh, MeshAsset, SceneObject, Transform};
        let mut scene = Scene::default();
        let floor = Mesh::new(
            vec![
                [-10., 0., -10.],
                [-10., 0., 10.],
                [10., 0., -10.],
                [10., 0., 10.],
            ],
            vec![[0, 1, 2], [2, 1, 3]],
        )
        .unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("Floor".into(), floor).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Floor".into(),
            transform: Transform::default(),
        });
        scene.objects.push(SceneObject {
            id: 2,
            parent: None,
            mesh: None,
            material: None,
            name: "Box".into(),
            transform: Transform {
                position: [0., 4., 0.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: 2,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        });
        let mut play =
            PlaySession::new_with_colliders(&scene, [10., 5., 10.], &scene.box_colliders).unwrap();
        play.set_mesh_colliders(&[1]).unwrap();
        let hit = play
            .boxcast_scene([0., 2., 0.], [0.25; 3], [0., -1., 0.], 5., false, Some(2))
            .unwrap()
            .unwrap();
        assert_eq!(hit.object, 1);
        assert!((hit.distance - 1.75).abs() < 0.001);
        for _ in 0..120 {
            play.advance(1. / 60.).unwrap();
        }
        assert!((play.scene().objects[1].transform.position[1] - 0.5).abs() < 0.01);
    }

    #[test]
    fn scene_raycast_all_orders_sources_and_deduplicates_objects() {
        use gana_core::{
            BoxBody, BoxCollider, HeightField, Mesh, MeshAsset, SceneObject, TerrainAsset,
            Transform,
        };
        let mut scene = Scene::default();
        let field = HeightField::flat(5, 5, 1., 0.).unwrap();
        let terrain = scene
            .add_asset(MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset {
            mesh: terrain,
            field,
        });
        let plane = Mesh::new(
            vec![[-2., 0., -2.], [-2., 0., 2.], [2., 0., -2.], [2., 0., 2.]],
            vec![[0, 1, 2], [2, 1, 3]],
        )
        .unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("Plane".into(), plane).unwrap())
            .unwrap();
        for (id, asset, y) in [
            (1, Some(terrain), 0.),
            (2, Some(mesh), 2.),
            (3, None, 4.),
            (4, None, 3.),
            (5, None, 6.),
            (6, None, 4.),
        ] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: asset,
                material: None,
                name: format!("Object {id}"),
                transform: Transform {
                    position: [0., y, 0.],
                    ..Default::default()
                },
            });
        }
        scene.box_colliders = vec![
            BoxCollider {
                object: 2,
                half_extents: [0.2; 3],
                trigger: false,
                body: None,
            },
            BoxCollider {
                object: 3,
                half_extents: [0.5; 3],
                trigger: false,
                body: None,
            },
            BoxCollider {
                object: 4,
                half_extents: [0.5; 3],
                trigger: true,
                body: None,
            },
            BoxCollider {
                object: 5,
                half_extents: [0.5; 3],
                trigger: false,
                body: Some(BoxBody::default()),
            },
            BoxCollider {
                object: 6,
                half_extents: [0.5; 3],
                trigger: false,
                body: None,
            },
        ];
        let mut play =
            PlaySession::new_with_colliders(&scene, [10.; 3], &scene.box_colliders).unwrap();
        play.set_mesh_colliders(&[2]).unwrap();
        let origin = [0.1, 10., 0.1];
        let direction = [0., -2., 0.];
        let hits = play
            .raycast_scene_all(origin, direction, 12., true, None)
            .unwrap();
        assert_eq!(
            hits.iter().map(|h| h.object).collect::<Vec<_>>(),
            [5, 3, 6, 4, 2, 1]
        );
        assert_eq!(
            play.raycast_scene(origin, direction, 12., true, None)
                .unwrap(),
            hits.first().copied()
        );
        let filtered = play
            .raycast_scene_all(origin, direction, 12., false, Some(5))
            .unwrap();
        assert_eq!(
            filtered.iter().map(|h| h.object).collect::<Vec<_>>(),
            [3, 6, 2, 1]
        );
        assert!(play
            .raycast_scene_all(origin, [0.; 3], 12., false, None)
            .is_err());
        assert!(play
            .raycast_scene_all(origin, direction, 0.1, false, None)
            .unwrap()
            .is_empty());
        let spheres = play
            .spherecast_scene_all(origin, 0.1, direction, 12., true, None)
            .unwrap();
        assert_eq!(
            spheres.iter().map(|h| h.object).collect::<Vec<_>>(),
            [5, 3, 6, 4, 2, 1]
        );
        assert_eq!(
            play.spherecast_scene(origin, 0.1, direction, 12., true, None)
                .unwrap(),
            spheres.first().copied()
        );
        let filtered = play
            .spherecast_scene_all(origin, 0.1, direction, 12., false, Some(5))
            .unwrap();
        assert_eq!(
            filtered.iter().map(|h| h.object).collect::<Vec<_>>(),
            [3, 6, 2, 1]
        );
        let overlap = play
            .spherecast_scene_all([0., 6., 0.], 0.1, direction, 0., false, None)
            .unwrap();
        assert_eq!(overlap[0].object, 5);
        assert_eq!(overlap[0].distance, 0.);
        assert!(play
            .spherecast_scene_all(origin, -1., direction, 12., false, None)
            .is_err());
        let boxes = play
            .boxcast_scene_all(origin, [0.1; 3], direction, 12., true, None)
            .unwrap();
        assert_eq!(
            boxes.iter().map(|h| h.object).collect::<Vec<_>>(),
            [5, 3, 6, 4, 2, 1]
        );
        assert_eq!(
            play.boxcast_scene(origin, [0.1; 3], direction, 12., true, None)
                .unwrap(),
            boxes.first().copied()
        );
        let filtered = play
            .boxcast_scene_all(origin, [0.1; 3], direction, 12., false, Some(5))
            .unwrap();
        assert_eq!(
            filtered.iter().map(|h| h.object).collect::<Vec<_>>(),
            [3, 6, 2, 1]
        );
        assert!(play
            .boxcast_scene_all(origin, [0.; 3], direction, 12., false, None)
            .is_err());
        let overlaps = play
            .overlap_box_scene_all([0., 3., 0.], [0.15, 3.1, 0.15], None)
            .unwrap();
        let mut objects: Vec<_> = overlaps.iter().map(|hit| hit.object).collect();
        objects.sort_unstable();
        assert_eq!(objects, [1, 2, 3, 5, 6]);
        assert!(overlaps
            .windows(2)
            .all(|p| p[0].depth > p[1].depth
                || (p[0].depth == p[1].depth && p[0].object < p[1].object)));
        assert_eq!(
            play.overlap_box_scene([0., 3., 0.], [0.15, 3.1, 0.15], None)
                .unwrap(),
            overlaps.first().copied()
        );
        let excluded = play
            .overlap_box_scene_all([0., 3., 0.], [0.15, 3.1, 0.15], Some(2))
            .unwrap();
        assert!(excluded.iter().all(|hit| hit.object != 2));
        let with_triggers = play
            .overlap_box_scene_all_filtered([0., 3., 0.], [0.15, 3.1, 0.15], true, None)
            .unwrap();
        assert!(with_triggers.iter().any(|hit| hit.object == 4));
        assert!(play
            .overlap_box_scene_all_filtered([0., 3., 0.], [0.15, 3.1, 0.15], true, Some(4))
            .unwrap()
            .iter()
            .all(|hit| hit.object != 4));
        assert!(play.overlap_box_scene_all([0.; 3], [0.; 3], None).is_err());
        let spheres = play
            .overlap_sphere_scene_all([0., 3., 0.], 4., true, None)
            .unwrap();
        assert_eq!(
            spheres.iter().map(|h| h.object).collect::<Vec<_>>(),
            [4, 3, 6, 2, 5, 1]
        );
        assert!(spheres
            .windows(2)
            .all(|p| p[0].depth > p[1].depth
                || (p[0].depth == p[1].depth && p[0].object < p[1].object)));
        let filtered = play
            .overlap_sphere_scene_all([0., 3., 0.], 4., false, Some(2))
            .unwrap();
        assert!(filtered.iter().all(|h| h.object != 2 && h.object != 4));
        let inside = play
            .overlap_sphere_scene_all([0., 6., 0.], 0.1, false, None)
            .unwrap();
        assert_eq!(inside[0].object, 5);
        assert!((inside[0].depth - 0.6).abs() < 0.0001);
        assert!(play
            .overlap_sphere_scene_all([0.; 3], f32::NAN, false, None)
            .is_err());
        for i in 0..80 {
            let origin = [
                ((i * 17 % 23) as f32 - 11.) * 0.13,
                10.,
                ((i * 7 % 19) as f32 - 9.) * 0.12,
            ];
            let direction = [((i * 3 % 11) as f32 - 5.) * 0.025, -1., 0.01];
            let triggers = i % 2 == 0;
            let exclude = if i % 3 == 0 { Some(3) } else { None };
            let rays = play
                .raycast_scene_all(origin, direction, 15., triggers, exclude)
                .unwrap();
            let spheres = play
                .spherecast_scene_all(origin, 0.15, direction, 15., triggers, exclude)
                .unwrap();
            let boxes = play
                .boxcast_scene_all(origin, [0.15; 3], direction, 15., triggers, exclude)
                .unwrap();
            assert_eq!(
                play.raycast_scene(origin, direction, 15., triggers, exclude)
                    .unwrap()
                    .map(|h| h.object),
                rays.first().map(|h| h.object)
            );
            assert_eq!(
                play.spherecast_scene(origin, 0.15, direction, 15., triggers, exclude)
                    .unwrap()
                    .map(|h| h.object),
                spheres.first().map(|h| h.object)
            );
            assert_eq!(
                play.boxcast_scene(origin, [0.15; 3], direction, 15., triggers, exclude)
                    .unwrap()
                    .map(|h| h.object),
                boxes.first().map(|h| h.object)
            );
        }
    }

    #[test]
    fn dynamic_boxes_land_on_heightfield_terrain() {
        use gana_core::{BoxBody, HeightField, MeshAsset, SceneObject, TerrainAsset, Transform};
        let field = HeightField::flat(33, 33, 1., 2.).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Terrain".into(),
            transform: Transform {
                position: [0., 1., 0.],
                ..Default::default()
            },
        });
        scene.objects.push(SceneObject {
            id: 2,
            parent: None,
            mesh: None,
            material: None,
            name: "Box".into(),
            transform: Transform {
                position: [0., 6., 0.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: 2,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        });
        let mut play =
            PlaySession::new_with_colliders(&scene, [10., 5., 10.], &scene.box_colliders).unwrap();
        for _ in 0..120 {
            play.advance(1. / 60.).unwrap();
        }
        assert!((play.scene().objects[1].transform.position[1] - 3.5).abs() < 0.01);
    }

    #[test]
    fn follow_camera_avoids_dynamic_boxes() {
        use gana_core::{BoxBody, SceneObject, Transform};
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Box".into(),
            transform: Transform {
                position: [0., 1.6, -2.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        });
        let play = PlaySession::new_with_colliders(&scene, [0.; 3], &scene.box_colliders).unwrap();
        let rig = crate::CameraRig {
            mode: crate::CameraMode::ThirdPerson,
            ..Default::default()
        };
        let pose = play.camera_pose(&rig, 0., 0.).unwrap();
        assert!((pose.position[2] + 1.3).abs() < 0.001);
    }

    #[test]
    fn follow_camera_avoids_registered_meshes() {
        use gana_core::{Mesh, MeshAsset, SceneObject, Transform};
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[-2., 0., 0.], [2., 0., 0.], [0., 4., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let id = scene
            .add_asset(MeshAsset::new("Wall".into(), mesh).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(id),
            material: None,
            name: "Wall".into(),
            transform: Transform {
                position: [0., 0., -2.],
                ..Default::default()
            },
        });
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        let rig = crate::CameraRig {
            mode: crate::CameraMode::ThirdPerson,
            ..Default::default()
        };
        assert_eq!(play.camera_pose(&rig, 0., 0.).unwrap().position[2], -4.);
        play.set_mesh_colliders(&[1]).unwrap();
        let pose = play.camera_pose(&rig, 0., 0.).unwrap();
        assert!((pose.position[2] + 1.8).abs() < 0.001);
    }
}

#[cfg(test)]
mod kinematic_tests {
    use super::*;
    use gana_core::{BoxCollider, SceneObject};

    #[test]
    fn kinematic_updates_reject_collision_and_are_atomic() {
        let mut scene = Scene::default();
        for id in 1..=3 {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: id.to_string(),
                transform: Default::default(),
            });
        }
        let collider = BoxCollider {
            object: 2,
            half_extents: [1.; 3],
            trigger: false,
            body: None,
        };
        let mut play = PlaySession::new_with_colliders(&scene, [0.; 3], &[collider]).unwrap();
        assert!(play
            .set_kinematic_positions(&[(1, [1.; 3]), (2, [2.; 3])])
            .is_err());
        assert_eq!(play.scene().objects[0].transform.position, [0.; 3]);
        assert!(play
            .set_kinematic_positions(&[(1, [1.; 3]), (1, [2.; 3])])
            .is_err());
        assert!(play
            .set_kinematic_positions(&[(1, [f32::NAN, 0., 0.])])
            .is_err());
        assert_eq!(play.moving_render_objects().count(), 0);
        play.set_kinematic_positions(&[(1, [1.; 3]), (3, [3.; 3])])
            .unwrap();
        assert_eq!(play.scene().objects[2].transform.position, [3.; 3]);
        play.set_kinematic_positions(&[(1, [4.; 3])]).unwrap();
        let mut moving: Vec<_> = play.moving_render_objects().map(|o| o.id).collect();
        moving.sort_unstable();
        assert_eq!(moving, [1, 3]);
    }
}
