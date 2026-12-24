use crate::{PlayerId, PlayerSnapshot, PoseInterpolator, RemotePose};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_REMOTE_SAMPLES: usize = 40;

/// Reliable notification that a player's movement history has a discontinuity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerRespawnEvent {
    pub player: PlayerId,
    pub snapshot: PlayerSnapshot,
    pub input_generation: u64,
    pub owner: bool,
}

impl PlayerRespawnEvent {
    pub fn encode(self) -> Result<Vec<u8>, String> {
        if self.player.0 == 0 || self.input_generation == 0 {
            return Err("Invalid respawn player".into());
        }
        let mut bytes = b"GPE1".to_vec();
        bytes.extend(self.player.0.to_le_bytes());
        bytes.extend(self.input_generation.to_le_bytes());
        bytes.push(u8::from(self.owner));
        bytes.extend(self.snapshot.encode()?);
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() != 58 || &bytes[..4] != b"GPE1" || bytes[20] > 1 {
            return Err("Invalid respawn packet".into());
        }
        let event = Self {
            player: PlayerId(u64::from_le_bytes(bytes[4..12].try_into().unwrap())),
            input_generation: u64::from_le_bytes(bytes[12..20].try_into().unwrap()),
            owner: bytes[20] != 0,
            snapshot: PlayerSnapshot::decode(&bytes[21..])?,
        };
        event.encode()?;
        Ok(event)
    }
}

/// Reliable interest membership change for a remote player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoteRosterEvent {
    pub tick: u64,
    pub player: PlayerId,
    pub present: bool,
}
impl RemoteRosterEvent {
    pub fn encode(self) -> Result<Vec<u8>, String> {
        if self.tick == 0 || self.player.0 == 0 {
            return Err("Invalid remote roster event".into());
        }
        let mut bytes = b"GRM1".to_vec();
        bytes.extend(self.tick.to_le_bytes());
        bytes.extend(self.player.0.to_le_bytes());
        bytes.push(u8::from(self.present));
        Ok(bytes)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() != 21 || &bytes[..4] != b"GRM1" || bytes[20] > 1 {
            return Err("Invalid remote roster packet".into());
        }
        let event = Self {
            tick: u64::from_le_bytes(bytes[4..12].try_into().unwrap()),
            player: PlayerId(u64::from_le_bytes(bytes[12..20].try_into().unwrap())),
            present: bytes[20] != 0,
        };
        event.encode()?;
        Ok(event)
    }
}

/// Roster-gated remote interpolation. Late state packets cannot revive a
/// departed player or precede its latest admission.
pub struct RemoteRoster {
    members: BTreeMap<PlayerId, u64>,
    last_event_tick: u64,
    tracks: RemotePlayerTracks,
}
impl RemoteRoster {
    pub fn new(capacity: usize, extrapolation: f64) -> Result<Self, String> {
        Ok(Self {
            members: BTreeMap::new(),
            last_event_tick: 0,
            tracks: RemotePlayerTracks::new(capacity, extrapolation)?,
        })
    }
    /// Apply reliably ordered membership events.
    pub fn apply_event(&mut self, event: RemoteRosterEvent) -> Result<(), String> {
        event.encode()?;
        if event.tick < self.last_event_tick {
            return Err("Stale remote roster event".into());
        }
        if event.present {
            if !self.members.contains_key(&event.player) && self.members.len() >= 1024 {
                return Err("Remote roster limit exceeded".into());
            }
            self.members.entry(event.player).or_insert(event.tick);
        } else {
            self.members.remove(&event.player);
            self.tracks.remove(event.player);
        }
        self.last_event_tick = event.tick;
        Ok(())
    }
    pub fn apply_batch(&mut self, batch: &RemotePlayerBatch) -> Result<usize, String> {
        batch.validate()?;
        let players: Vec<_> = batch
            .players
            .iter()
            .copied()
            .filter(|p| {
                self.members
                    .get(&p.player)
                    .is_some_and(|&joined| batch.tick >= joined)
            })
            .collect();
        if players.is_empty() {
            return Ok(0);
        }
        self.tracks.apply(&RemotePlayerBatch {
            tick: batch.tick,
            players,
        })
    }
    pub fn tracks(&self) -> &RemotePlayerTracks {
        &self.tracks
    }

    /// Apply a discontinuity only for a currently admitted remote player.
    pub fn snap(&mut self, tick: u64, player: RemotePlayerSample) -> Result<bool, String> {
        RemotePlayerBatch {
            tick,
            players: vec![player],
        }
        .validate()?;
        if !self
            .members
            .get(&player.player)
            .is_some_and(|&joined| tick >= joined)
        {
            return Ok(false);
        }
        self.tracks.snap(tick, player)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RemotePlayerSample {
    pub player: PlayerId,
    pub position: [f32; 3],
    pub vertical_velocity: f32,
    pub grounded: bool,
}
impl RemotePlayerSample {
    pub fn from_snapshot(player: PlayerId, snapshot: PlayerSnapshot) -> Self {
        Self {
            player,
            position: snapshot.position,
            vertical_velocity: snapshot.vertical_velocity,
            grounded: snapshot.grounded,
        }
    }
}

/// An independently deliverable batch of remote player states for one tick.
#[derive(Clone, Debug, PartialEq)]
pub struct RemotePlayerBatch {
    pub tick: u64,
    pub players: Vec<RemotePlayerSample>,
}
impl RemotePlayerBatch {
    fn validate(&self) -> Result<(), String> {
        if self.tick == 0 || self.players.is_empty() || self.players.len() > MAX_REMOTE_SAMPLES {
            return Err("Invalid remote player batch".into());
        }
        let mut ids = BTreeSet::new();
        for player in &self.players {
            if player.player.0 == 0
                || !ids.insert(player.player)
                || !player
                    .position
                    .iter()
                    .all(|v| v.is_finite() && v.abs() <= 1e9)
                || !player.vertical_velocity.is_finite()
                || player.vertical_velocity.abs() > 1e6
            {
                return Err("Invalid remote player sample".into());
            }
        }
        Ok(())
    }
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        let mut bytes = b"GRP1".to_vec();
        bytes.extend(self.tick.to_le_bytes());
        bytes.push(self.players.len() as u8);
        for player in &self.players {
            bytes.extend(player.player.0.to_le_bytes());
            for value in player
                .position
                .into_iter()
                .chain([player.vertical_velocity])
            {
                bytes.extend(value.to_le_bytes());
            }
            bytes.push(u8::from(player.grounded));
        }
        Ok(bytes)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        const RECORD: usize = 25;
        if bytes.len() < 13 || &bytes[..4] != b"GRP1" {
            return Err("Invalid remote player packet".into());
        }
        let count = usize::from(bytes[12]);
        if count > MAX_REMOTE_SAMPLES || bytes.len() != 13 + count * RECORD {
            return Err("Invalid remote player count".into());
        }
        let tick = u64::from_le_bytes(bytes[4..12].try_into().unwrap());
        let mut players = Vec::with_capacity(count);
        let (records, _) = bytes[13..].as_chunks::<RECORD>();
        for record in records {
            if record[24] > 1 {
                return Err("Invalid remote grounded flag".into());
            }
            let value = |i| f32::from_le_bytes(record[i..i + 4].try_into().unwrap());
            players.push(RemotePlayerSample {
                player: PlayerId(u64::from_le_bytes(record[..8].try_into().unwrap())),
                position: [value(8), value(12), value(16)],
                vertical_velocity: value(20),
                grounded: record[24] != 0,
            });
        }
        let batch = Self { tick, players };
        batch.validate()?;
        Ok(batch)
    }
}

struct Track {
    tick: u64,
    position: [f32; 3],
    vertical_velocity: f32,
    last_snap_tick: u64,
    grounded: bool,
    poses: PoseInterpolator,
}

/// Per-player interpolation histories. Remove tracks when roster membership ends.
pub struct RemotePlayerTracks {
    tracks: BTreeMap<PlayerId, Track>,
    capacity: usize,
    extrapolation: f64,
}
impl RemotePlayerTracks {
    pub fn new(capacity: usize, extrapolation: f64) -> Result<Self, String> {
        PoseInterpolator::new(capacity, extrapolation)?;
        Ok(Self {
            tracks: BTreeMap::new(),
            capacity,
            extrapolation,
        })
    }
    /// Ignore older or duplicate samples independently for each player.
    pub fn apply(&mut self, batch: &RemotePlayerBatch) -> Result<usize, String> {
        batch.validate()?;
        let new = batch
            .players
            .iter()
            .filter(|p| !self.tracks.contains_key(&p.player))
            .count();
        if self.tracks.len() + new > 1024 {
            return Err("Remote player limit exceeded".into());
        }
        let mut updated = 0;
        for player in &batch.players {
            if self
                .tracks
                .get(&player.player)
                .is_some_and(|t| t.tick >= batch.tick)
            {
                continue;
            }
            let velocity =
                self.tracks
                    .get(&player.player)
                    .map_or([0., player.vertical_velocity, 0.], |t| {
                        let seconds = (batch.tick - t.tick) as f64 / 60.;
                        let mut v = std::array::from_fn(|i| {
                            ((f64::from(player.position[i]) - f64::from(t.position[i])) / seconds)
                                .clamp(-1e6, 1e6) as f32
                        });
                        v[1] = player.vertical_velocity;
                        v
                    });
            if let std::collections::btree_map::Entry::Vacant(entry) =
                self.tracks.entry(player.player)
            {
                entry.insert(Track {
                    tick: batch.tick,
                    position: player.position,
                    vertical_velocity: player.vertical_velocity,
                    last_snap_tick: 0,
                    grounded: player.grounded,
                    poses: PoseInterpolator::new(self.capacity, self.extrapolation)?,
                });
            }
            let track = self.tracks.get_mut(&player.player).unwrap();
            track.poses.push(RemotePose {
                time: batch.tick as f64 / 60.,
                position: player.position,
                velocity,
                rotation: Default::default(),
            })?;
            track.tick = batch.tick;
            track.position = player.position;
            track.vertical_velocity = player.vertical_velocity;
            track.grounded = player.grounded;
            updated += 1;
        }
        Ok(updated)
    }
    pub fn sample(&self, player: PlayerId, time: f64) -> Result<Option<RemotePose>, String> {
        match self.tracks.get(&player) {
            Some(track) => track.poses.sample(time),
            None => Ok(None),
        }
    }
    pub fn grounded(&self, player: PlayerId) -> Option<bool> {
        self.tracks.get(&player).map(|t| t.grounded)
    }

    /// Snap a remote player to an authoritative discontinuity such as a
    /// respawn. If newer samples arrived first, snap to the latest sample.
    pub fn snap(&mut self, tick: u64, player: RemotePlayerSample) -> Result<bool, String> {
        RemotePlayerBatch {
            tick,
            players: vec![player],
        }
        .validate()?;
        if self
            .tracks
            .get(&player.player)
            .is_some_and(|track| track.last_snap_tick >= tick)
        {
            return Ok(false);
        }
        if !self.tracks.contains_key(&player.player) && self.tracks.len() >= 1024 {
            return Err("Remote player limit exceeded".into());
        }
        let (sample_tick, sample) = self
            .tracks
            .get(&player.player)
            .filter(|track| track.tick > tick)
            .map_or((tick, player), |track| {
                (
                    track.tick,
                    RemotePlayerSample {
                        player: player.player,
                        position: track.position,
                        vertical_velocity: track.vertical_velocity,
                        grounded: track.grounded,
                    },
                )
            });
        let mut poses = PoseInterpolator::new(self.capacity, self.extrapolation)?;
        poses.push(RemotePose {
            time: sample_tick as f64 / 60.,
            position: sample.position,
            velocity: [0., sample.vertical_velocity, 0.],
            rotation: Default::default(),
        })?;
        self.tracks.insert(
            player.player,
            Track {
                tick: sample_tick,
                position: sample.position,
                vertical_velocity: sample.vertical_velocity,
                last_snap_tick: tick,
                grounded: sample.grounded,
                poses,
            },
        );
        Ok(true)
    }

    pub fn remove(&mut self, player: PlayerId) -> bool {
        self.tracks.remove(&player).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respawn_event_round_trips_and_rejects_invalid_packets() {
        let event = PlayerRespawnEvent {
            player: PlayerId(7),
            input_generation: 1,
            owner: true,
            snapshot: PlayerSnapshot {
                tick: 12,
                processed_input: 4,
                position: [3., 2., 1.],
                vertical_velocity: 0.,
                grounded: true,
            },
        };
        let bytes = event.encode().unwrap();
        assert_eq!(PlayerRespawnEvent::decode(&bytes).unwrap(), event);
        assert!(PlayerRespawnEvent::decode(&bytes[..57]).is_err());
        assert!(PlayerRespawnEvent {
            player: PlayerId(0),
            ..event
        }
        .encode()
        .is_err());
    }

    #[test]
    fn late_respawn_snaps_to_latest_sample_without_rewinding() {
        let mut tracks = RemotePlayerTracks::new(4, 0.1).unwrap();
        let sample = |x| RemotePlayerSample {
            player: PlayerId(1),
            position: [x, 0., 0.],
            vertical_velocity: 0.,
            grounded: true,
        };
        for (tick, x) in [(60, 0.), (120, 100.), (150, 101.)] {
            tracks
                .apply(&RemotePlayerBatch {
                    tick,
                    players: vec![sample(x)],
                })
                .unwrap();
        }
        assert!(tracks.snap(120, sample(100.)).unwrap());
        assert_eq!(
            tracks.sample(PlayerId(1), 2.).unwrap().unwrap().position[0],
            101.
        );
        assert!(!tracks.snap(120, sample(100.)).unwrap());
        assert_eq!(
            tracks
                .apply(&RemotePlayerBatch {
                    tick: 140,
                    players: vec![sample(9.)]
                })
                .unwrap(),
            0
        );
    }

    #[test]
    fn snap_replaces_history_and_rejects_older_samples() {
        let mut tracks = RemotePlayerTracks::new(4, 0.1).unwrap();
        let sample = |x| RemotePlayerSample {
            player: PlayerId(1),
            position: [x, 0., 0.],
            vertical_velocity: 0.,
            grounded: true,
        };
        let batch = |tick, x| RemotePlayerBatch {
            tick,
            players: vec![sample(x)],
        };
        tracks.apply(&batch(60, 0.)).unwrap();
        tracks.apply(&batch(120, 2.)).unwrap();
        tracks.apply(&batch(180, 100.)).unwrap();
        assert!(tracks.snap(180, sample(100.)).unwrap());
        assert_eq!(
            tracks.sample(PlayerId(1), 2.5).unwrap().unwrap().position[0],
            100.
        );
        assert_eq!(tracks.apply(&batch(150, 3.)).unwrap(), 0);
        assert!(!tracks.snap(170, sample(4.)).unwrap());
        assert!(tracks.snap(190, sample(f32::NAN)).is_err());
        assert_eq!(
            tracks.sample(PlayerId(1), 3.).unwrap().unwrap().position[0],
            100.
        );
    }

    #[test]
    fn roster_snap_cannot_revive_departed_or_pre_admission_players() {
        let mut roster = RemoteRoster::new(4, 0.1).unwrap();
        let player = RemotePlayerSample {
            player: PlayerId(1),
            position: [10., 0., 0.],
            vertical_velocity: 0.,
            grounded: true,
        };
        assert!(!roster.snap(10, player).unwrap());
        roster
            .apply_event(RemoteRosterEvent {
                tick: 20,
                player: player.player,
                present: true,
            })
            .unwrap();
        assert!(!roster.snap(19, player).unwrap());
        assert!(roster.snap(20, player).unwrap());
        roster
            .apply_event(RemoteRosterEvent {
                tick: 30,
                player: player.player,
                present: false,
            })
            .unwrap();
        assert!(!roster.snap(31, player).unwrap());
        assert!(roster.tracks().sample(player.player, 1.).unwrap().is_none());
    }

    #[test]
    fn remote_batches_are_bounded_and_reject_duplicate_players() {
        let sample = RemotePlayerSample {
            player: PlayerId(1),
            position: [1., 2., 3.],
            vertical_velocity: -1.,
            grounded: false,
        };
        let batch = RemotePlayerBatch {
            tick: 10,
            players: vec![sample],
        };
        let bytes = batch.encode().unwrap();
        assert_eq!(RemotePlayerBatch::decode(&bytes).unwrap(), batch);
        assert!(RemotePlayerBatch {
            tick: 10,
            players: vec![sample, sample]
        }
        .encode()
        .is_err());
        let mut invalid = bytes;
        invalid[21..25].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(RemotePlayerBatch::decode(&invalid).is_err());
    }

    #[test]
    fn remote_tracks_interpolate_and_ignore_stale_batches() {
        let mut tracks = RemotePlayerTracks::new(4, 0.1).unwrap();
        let batch = |tick, x| RemotePlayerBatch {
            tick,
            players: vec![RemotePlayerSample {
                player: PlayerId(1),
                position: [x, 0., 0.],
                vertical_velocity: 0.,
                grounded: true,
            }],
        };
        assert_eq!(tracks.apply(&batch(60, 0.)).unwrap(), 1);
        assert_eq!(tracks.apply(&batch(120, 2.)).unwrap(), 1);
        assert_eq!(tracks.apply(&batch(90, 99.)).unwrap(), 0);
        assert_eq!(
            tracks.sample(PlayerId(1), 1.5).unwrap().unwrap().position[0],
            1.
        );
        assert!(tracks.remove(PlayerId(1)));
        assert!(tracks.sample(PlayerId(1), 1.5).unwrap().is_none());
    }

    #[test]
    fn roster_rejects_late_samples_after_departure_and_rejoin() {
        let mut roster = RemoteRoster::new(4, 0.1).unwrap();
        let id = PlayerId(1);
        let event = RemoteRosterEvent {
            tick: 10,
            player: id,
            present: true,
        };
        roster
            .apply_event(RemoteRosterEvent::decode(&event.encode().unwrap()).unwrap())
            .unwrap();
        let batch = RemotePlayerBatch {
            tick: 11,
            players: vec![RemotePlayerSample {
                player: id,
                position: [0.; 3],
                vertical_velocity: 0.,
                grounded: true,
            }],
        };
        assert_eq!(roster.apply_batch(&batch).unwrap(), 1);
        roster
            .apply_event(RemoteRosterEvent {
                tick: 12,
                present: false,
                ..event
            })
            .unwrap();
        assert_eq!(roster.apply_batch(&batch).unwrap(), 0);
        roster
            .apply_event(RemoteRosterEvent { tick: 15, ..event })
            .unwrap();
        assert_eq!(roster.apply_batch(&batch).unwrap(), 0);
        assert!(roster.apply_event(event).is_err());
    }
}
