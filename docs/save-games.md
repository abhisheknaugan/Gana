# Local save games

The runtime SaveStore stores versioned, checksummed payloads in a trusted local
directory. Slot names contain up to 64 ASCII letters, digits, underscores or
hyphens. Windows reserved device names are rejected. Slot names follow the
filesystem's case rules. Each payload is limited to 16 MiB.

## Saving and recovery

Create a store with the current nonzero application schema version. Calling
`save` serializes writers per slot using an OS file lock. A valid previous
primary is copied to a backup before the new primary is atomically renamed
into place. A corrupt primary leaves the existing backup intact. An older
application refuses to overwrite a newer primary or a backup with a newer
header. Temporary files are created
beside the destination and synced before rename. On Unix the directory is also
synced. A directory-sync error can occur after the rename has committed.
Filesystem and power-loss guarantees depend on the platform and storage.

`load` reads the primary. `load_with_recovery` accepts an explicit policy and
reports whether it read the primary or backup. Backup fallback occurs only for
missing or corrupt primaries. Other filesystem errors are returned. Call
`restore_backup` to replace a missing or corrupt primary with its verified
backup. A valid primary is protected from restoration.

`load_migrated` applies sequential application migrations in memory and
rejects future versions. The caller supplies the migration for each version.
Neither save copy changes until the caller explicitly saves the result.
The CRC detects accidental corruption and provides no authentication.

## Catalog and world overlays

`list_slots` reports the validity and size of primary and backup copies.
The default verification budget is 256 MiB. Use `list_slots_with_limit` to
choose a different byte budget. Directory and slot counts are bounded.

`save_world_changes` and `load_world_changes` integrate persistent world
transform overlays with the save store. Supply a stable, nonzero 128-bit
world ID assigned by the application. The save envelope binds the overlay to
that ID and rejects accidental cross-world loads. Both methods validate cell
references against the supplied world catalog. Loading does not modify scene cells. Apply the
overlay through `WorldChanges::apply_to_cell` to validate the source objects
and transforms. The ID is not authentication. Schema migrations receive the
entire envelope.

## Play checkpoints

`PlaySession::save_game_checkpoint` stores the player position, velocity,
grounded state, view, committed clock and water ticks, light intensity,
localization, visual graph state, scene behavior state, dynamic boxes,
cinematic playback and world overlays in one slot. The graph definition,
behavior configuration and dynamic body topology must match on load.
`load_game_checkpoint` validates every section before changing the session
and returns the world overlay for the caller to apply to its cells.
Interpolation resumes at the restored position. Input and transient UI,
trigger and graph events are cleared.

Behavior checkpoint version 2 also stores mailbox conditions and action
statuses, and elapsed timed actions. Restoring cancels old host actions and
announces resumed pending actions with fresh generations. Hosts should
reconcile active actions after a mailbox overflow. External action effects
remain the host's responsibility. Version 1 checkpoints still load, with
running timers restarted.

The lower-level `SaveStore::save_game_session` and `load_game_session`
persist world overlays and scene behaviors without player or graph state.
Both APIs support the save store's recovery and migration policies.

Play checkpoint version 2 records box positions, velocities, solver settings,
gravity, buoyancy, distance constraints and stationary anchors. Anchor positions
are checked against the scene before restoration. It also records the active
cinematic timeline, playback flags, precise time and pending marker events.
Scene-owned timelines must match the current scene. Custom timelines are
embedded in the checkpoint. Version 1 remains readable for sessions without
dynamic bodies.

Streamed sessions use play checkpoint version 3. It records resident and
suspended boxes, buoyancy and solver settings. Authored distance constraints
are rebuilt from resident cells and runtime topology changes are rejected.
Resident definitions must match the save. Suspended definitions are checked
when their cells return. Bodies absent from the save use their authored initial
state. The combined resident and suspended limit is 4,096 bodies. Versions 1
and 2 cannot restore into streamed sessions. The host remains responsible for
loading the required cells and applying returned world changes.

Version 4 additionally records the authored source cell for bodies that cross
cell boundaries. The streaming host uses those records to pin the source and
load collision around the current or suspended body position. Invalid or
duplicate migration records are rejected before session state is committed.

The ordinary play checkpoint does not capture the world-origin frame. Restore
it into the same local coordinate frame.

`save_game_checkpoint_with_origin` wraps the play checkpoint with the current
world origin and its grid and threshold policy. Supply the matching origin to
`load_game_checkpoint_with_origin` through `CheckpointFrame`. Restoration
validates the policy and exact local shift, stages the session in the saved
frame, and commits after the inner checkpoint validates. The caller must
apply returned world overlays as usual. Legacy play checkpoints continue to
use the ordinary load API.

When changing frames, pass any scene particle and audio systems and listener
motion in `CheckpointFrame`. Hold the audio-device lock during the call. These
systems are shifted into the restored frame, and their playback time is not
rewound. External gameplay and network sessions are not captured. The caller
must supply the frame actually used by the session and reconcile external
systems separately.

The standalone Windows player offers opt-in streamed quick saves. Its live
restore checks the saved character's immediate collision cells before installing
the overlay. Invalid cells leave the session and origin unchanged. The host
rebuilds resident presentation after streaming completes, so particle and audio
playback restart. Camera and migrating-body residency are checked during the
subsequent stream sync. See the [player guide](standalone-player.md) for controls
and the world ID requirement.

## Checksum measurement

The ignored `save_checksum_benchmark` test compares the table implementation
with the bitwise reference in a release build. One Windows run processed
32 MiB in 51.0 ms with the table and 111.5 ms with the reference. This is a
synthetic single-run measurement and varies by machine and load.
