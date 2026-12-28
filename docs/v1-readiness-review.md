# Version-one readiness review

## Review basis

The [production bottleneck audit](production-bottleneck-audit.md) adds a
cross-system review of capacity limits, resource ownership and qualification
work. It supplements the individual acceptance checks below.

This source and test review compares the [V1 contract](v1-scope.md) with the checkout at `06a4faad`. It covers all 29 requirement areas. An open gate has a concrete limitation described below. Unassessed gates still need end-to-end evidence. This review does not establish release readiness or exhaustively test every input, platform and hardware configuration.

The workspace all-target tests passed on Windows. The Windows player package smoke test passed on NVIDIA OpenGL 4.6 using its small graph and rigid-box fixture. That fixture does not exercise the reference world, all editor workflows or other operating systems. Ignored tests and native platform checks outside this review remain unverified.

## V1-01

**Open G01.** The native editor starts in its workspace. Its project setting currently stores the new-scene environment preset. The project launcher and switching workflow still need delivery. See [editor startup](../crates/gana_editor/src/main.rs) and [settings](../crates/gana_editor/src/editor_chrome.rs).

Verify clean-install creation, switching, portable paths and interrupted-save recovery together.

## V1-02

**Open G01.** The dock stores specific scene, inspector and bottom arrangements. General arbitrary split and tab layout trees remain open. See [dock state](../crates/gana_editor/src/dock.rs).

Exercise arbitrary splits, floating, DPI changes and restart restoration with keyboard navigation.

## V1-03

**Open G02.** Prefab validation rejects nested links and capture can require flattening. That prevents the nested override and reimport scenario in the gate. See [prefab validation](../crates/gana_core/src/prefab.rs).

Define nested identity and override semantics, then test reimport, undo and reload.

## V1-04

General mesh and texture payloads can still be embedded in the bounded scene
document. External cooked products and stable references need acceptance tests
for large assets, reuse, migration and missing dependencies. See audit B01 to B05.

**Open G01.** The browser enumerates project models and embedded mesh assets. Its item types do not include standalone audio or textures. See [browser items](../crates/gana_editor/src/browser.rs) and [catalog filtering](../crates/gana_assets/src/project.rs).

Exercise typed previews, dependency failures and stable IDs across reimport for each supported asset type. World partitioning preserves virtual material bindings for cell meshes and global vegetation. World export packages checked virtual products. Windows streamed preview and gameplay now use the virtual page renderer. Qualify GPU rendering and residency changes during representative traversal.

## V1-05

**Open G03.** The catalog recognizes WAV for audio, and its texture decoder produces bounded RGBA8 images. Compressed long audio and an HDR environment import path are still required by the contract. See [catalog formats](../crates/gana_assets/src/project.rs), [texture decoding](../crates/gana_assets/src/lib.rs) and [WAV decoding](../crates/gana_assets/src/wav.rs).

Run a supported and rejected format corpus through import, preview, cooking and playback.

## V1-06

**Open G02.** The material workspace edits scene material properties. The gameplay graph editor and material shader code do not provide a visual material graph compiler. See [material workspace](../crates/gana_editor/src/editor_chrome.rs), [graph editor](../crates/gana_editor/src/graph_editor.rs) and [material shader](../crates/gana_runtime/src/material_shader.rs).

Verify shared material graphs, instances, validation and runtime parity on a reference material chart.

## V1-07

**Open G01.** Native player startup is Windows-only. Runtime GL renderer components and Windows smoke paths exist, but native Linux and macOS player rendering are still required. See [platform entry point](../crates/gana_editor/src/main.rs) and [runtime renderer](../crates/gana_runtime/src/gl_scene_renderer.rs).

Compare editor and player captures on each target and measure the named hardware baseline. The performance target remains unverified.

## V1-08

**Open G01.** Weather keys now persist, stream and drive cloud coverage, fog and surface wetness in the Windows player. The editor supports key editing and preview. Rain and snow rendering, vegetation wind response and full exported transition qualification remain open. See [weather timeline](../crates/gana_core/src/weather.rs) and [editor controls](../crates/gana_editor/src/editor.rs).

Author and replay a day/night weather transition with matching water, fog and vegetation in the player.

## V1-09

**Open G01.** The editor previews tiled PGM and grayscale PNG imports with tile size, spacing, height range and a base data estimate. A focused test checks seam sculpting, collision and scene reload. See [editor import](../crates/gana_editor/src/heightmap_import.rs) and [tiled heightmaps](../crates/gana_core/src/terrain_pgm.rs).

Verify a representative streamed terrain with collision during traversal on each declared target.

## V1-10

**Open G01.** Species profiles, density maps and runtime instance preparation exist. The editor binds meshes, edits the scene profile and previews generated instances in the viewport. Density painting and scene persistence are connected. Vegetation casts directional shadows in the editor, including textured alpha cutouts. The standalone player now renders local directional shadows for scene geometry, terrain and vegetation. Steady views reuse the shadow map after streaming settles. Distant coverage and moving-view traversal cost still require qualification. See [vegetation profiles](../crates/gana_core/src/vegetation_profile.rs), [density maps](../crates/gana_core/src/vegetation_density.rs), [scene vegetation](../crates/gana_runtime/src/scene_vegetation.rs) and [terrain tools](../crates/gana_editor/src/terrain_toolbar.rs).

Connect species, seeded placement, exclusions and density editing to saved scenes. Verify viewport and player submission under traversal budgets.

## V1-11

World cell snapshots retain virtual material bindings and reject conflicting shared channels. Streamed preview rendering for those bindings remains open.

Cell counts and decoded cell estimates do not cover global data, transient
copies or all GPU allocations. Coordinated residency and pressure recovery
remain unverified. See audit B06 to B18.

**Open G03.** The [standalone player](../crates/gana_player/src/world.rs)
supports read-only preview, headless route checks and static streamed gameplay.
Tests exercise movement, collision, trigger transitions, global graph and UI
state, localization, object interactions and Windows rendering. Audio and
particle residency and global vegetation resources are integrated. Dynamic
boxes cross cells with pinned sources and retain state across play checkpoints.
The standalone window coordinates origin rebasing. A deterministic 10 km
terrain, water and vegetation fixture passes headless spatial route checks on
Windows. A separate headless verifier drives the actual character across the
tile grid and back with collision and origin shifts. See the [reference world guide](reference-world.md) and
[player guide](standalone-player.md).
Layer-aware checkpoints also preserve names and disabled patches in the same
slot. Restore rejects mismatched layer and play overrides before installation.
Headless checkpoints restore transform overlays and collision together with
the origin and play state. Tests cover a fresh session and rejected overlays.
Optional streamed cell HLOD supports offline static proxy baking, conservative
mesh reduction and source validation. A Windows GPU smoke exercises selection.

The headless speed probe traverses the reference grid at 30 units per second
with HLOD selection and sampled process working-set evidence. It uses character
collision and does not simulate vehicle dynamics. The reference fixture has one
proxy group. A separate kinematic vehicle verifier exercises steering and
streamed static collision with origin rebasing. Optional resident HLOD selection
now follows the vehicle pose. Interactive vehicle dynamics, GPU memory and
rendered frame measurements remain open.

The Windows debug vehicle verifier completed the 10-by-10 reference grid
out and back at a requested 35 units per second. It reached 198 waypoints,
performed 61 origin shifts and recorded zero blocked ticks. The peak estimate
was 223,920 resident cell bytes. This estimate excludes process and GPU memory.

With a bake containing one proxy group in one cell, the same route selected
that proxy for 2,190 ticks. A separate three-tile-side test covers proxy
selection after rebasing. The fixture has limited HLOD coverage.

Opt-in Windows quick saves restore the origin, view and world overlays. Tests
cover effect coordination, rejected collision cells and the windowed save/load
path. Particle and audio playback restart after loading. Camera and migrating
body residency are checked on the next stream sync.

Windows streamed play prepares proxy IO and validation on a background worker,
with source geometry used while preparation is pending or fails. Tests cover
superseded requests, cancellation, corrupt proxies and recovery. Snapshot copies
and GPU uploads remain on the presentation path.

An optional version 2 bake provides a cell root and two spatial children for
cells with at least four static objects. Tests exercise near, intermediate and
far selection, edit invalidation, worker loading and malformed child records.

Opt-in distant scenery loads validated cell roots without installing gameplay
cells. Tests cover persistent override exclusion, corrupt proxy isolation,
bounded selection and Windows rendering. The worker decodes source cells for
validation, so temporary memory and IO need broader qualification.
The synthetic release latency probe reports 1.52 ms resident-only and 3.06 ms
with 32 distant proxies at the warm upper median, including 1 ms polling.

Optional cross-cell roots combine up to four validated distant cells. Tests
cover partial regions, damaged roots, negative coordinates and rebased origins.
The synthetic release probe reduced 32 cell objects to 16 region objects with
warm upper median preparation of 3.04 ms and 3.05 ms respectively.

Run representative vehicle movement with HLOD and full memory measurements. Add
larger HLOD hierarchies and qualify distant scenery under production workloads. Extend persistent
edits beyond authored transforms and qualify interactive checkpoints on broader worlds.
The headless walk covers the tile grid with origin shifts. Spatial profiles
enforce cell budgets. These checks do not establish
full gameplay or platform acceptance.

## V1-12

**Needs verification.** Box bodies, distance limits and separate rigid-box simulation paths exist. Their capabilities differ from the full shape and constraint target. See [authored colliders](../crates/gana_core/src/collider.rs), [rigid adapter](../crates/gana_runtime/src/scene_rigid_boxes.rs) and [play session](../crates/gana_runtime/src/session.rs).

Authored box filters now round-trip through scene and world-cell formats and
control rigid preview contacts and translational play box pairs. Prefab capture
and synchronization preserve filters as collider overrides. Terrain, mesh,
character and trigger behavior remains outside these pair masks.
The inspector creates and edits center-distance limits between solid boxes.
Removing an endpoint prunes its limits, and edits that invalidate a limit are
rejected. Prefab capture and cross-cell export still reject limits.
Verify supported shapes, filters and character movement in normal play and export.

## V1-13

**Open G02.** The animation state machine is a runtime API. The character preview exposes clip and retarget controls, while the inspected editor has no animation-machine authoring binding. See [animation machine](../crates/gana_runtime/src/animation_machine.rs) and [character preview](../crates/gana_editor/src/character_preview.rs).

Author a locomotion state machine with retargeting, root motion and IK, then run it on a scene character.

## V1-14

**Needs verification.** Input actions, play sessions and behavior hosts exist. Their presence does not establish the complete third-person gameplay loop. See [input](../crates/gana_runtime/src/input.rs), [play session](../crates/gana_runtime/src/session.rs) and [behavior runtime](../crates/gana_runtime/src/scene_behavior_runtime.rs).

Build a reusable interaction with input remapping and a scene transition in a standalone game.

## V1-15

**Open G01.** The editor's graph binding writes the scene graph. Per-entity graph documents and runtime bindings exist separately. The inspected editor binding does not author those documents. See [editor binding](../crates/gana_editor/src/editor.rs), [entity graph document](../crates/gana_runtime/src/scene_behavior_graph_document.rs) and [graph debugger](../crates/gana_runtime/src/graph_debug.rs).

Bind two entities in the editor, reuse graph logic and inspect live breakpoints and values in play.

## V1-16

**Open G03.** Navigation and behavior-host APIs exist. The inspected editor paths do not bind the navigation behavior host into a complete authoring and debugging workflow. See [navigation host](../crates/gana_runtime/src/navigation_behavior_host.rs) and [behavior runtime](../crates/gana_runtime/src/scene_behavior_runtime.rs).

Place agents, author behavior, move an obstacle and inspect route changes while streaming tiles.

## V1-17

**Needs verification.** The mixer supports buses, zones and voice limits. Editor controls include a bus choice on an emitter and a Windows audio output path. See [mixer](../crates/gana_runtime/src/audio.rs), [editor bus control](../crates/gana_editor/src/editor.rs) and [audio output](../crates/gana_win32/src/audio_output.rs).

Verify reusable sound authoring, mix changes, long playback and device recovery on the declared targets.

## V1-18

**Needs verification.** Scene particle settings, emission and runtime instance preparation exist. Reusable asset lifecycle and packaged budget behavior need end-to-end evidence. See [particle settings](../crates/gana_core/src/particles.rs) and [scene particles](../crates/gana_runtime/src/scene_particles.rs).

Create, reuse and trigger an effect from a packaged scene and measure its cost.

## V1-19

**Needs verification.** The UI editor supports layout editing and localization preview. The runtime tree supports focus and activation. See [UI editor](../crates/gana_editor/src/ui_editor.rs) and [UI runtime](../crates/gana_runtime/src/ui.rs).

Exercise controller navigation, focus order and scaling in a packaged HUD and settings menu.

## V1-20

**Open G01.** The cinematic timeline stores a camera sequence and named events. Its data model has no animation or audio track collection. See [timeline model](../crates/gana_runtime/src/timeline.rs).

Extend the track model and test authoring, scrubbing, event delivery, skipping and gameplay handoff.

## V1-21

**Needs verification.** Save storage supports recovery and migration, and play checkpoints can include an origin frame. Audio and particles require coordinated handling and network sessions are outside the checkpoint contract. See [save store](../crates/gana_runtime/src/save_game.rs) and [checkpoint handling](../crates/gana_runtime/src/session.rs).

Save, restart and recover a world with dynamic bodies and rebasing. Explicitly document unsupported state.

## V1-22

**Open G01.** Server and client libraries provide UDP sessions and prediction. The workspace has no dedicated server executable target. See [server](../crates/gana_runtime/src/multiplayer_server.rs), [client](../crates/gana_runtime/src/multiplayer_client.rs) and [runtime targets](../crates/gana_runtime/Cargo.toml).

Deliver a headless launch workflow and test eight clients with loss, jitter, reconnect and invalid input.

## V1-23

**Open G01.** Windows exports now copy the independently built
[gana_player](../crates/gana_player/src/main.rs) executable. The player loads
packaged scenes and sidecars without editor dependencies. The Windows GPU smoke
test checks scene geometry, UI pixels and input, and particle rendering runs
through the player. The [relocation test](../crates/gana_player/tests/package.rs)
also exercises headless loading. See the [player guide](standalone-player.md).

Linux and macOS have headless scene execution but no native graphical player.
Windows rendering still needs parity validation for the full authored feature
set, including environment effects, animation and transparent ordering. The
release gate remains open until all declared targets pass.

## V1-24

**Needs verification.** The workspace contains a plugin API and example plugin. Existing CI builds and tests the workspace. See [workspace](../Cargo.toml) and [CI](../.github/workflows/ci.yml).

Build a new extension and a game from a clean checkout using the documented public API and command-line workflow.

## V1-25

**Needs verification.** Scene serialization and world change history provide building blocks for team workflows. A clean merge of independent edits and reproducible cooked output require a dedicated test. See [scene serialization](../crates/gana_core/src/scene_io.rs) and [world changes](../crates/gana_runtime/src/world_change_history.rs).

Test two branches with independent and conflicting edits, including asset moves and rebuilds.

## V1-26

**Needs verification.** Localization catalogs and input action mapping exist. Native text composition, controller remapping and preference persistence need full workflow evidence. See [localization](../crates/gana_runtime/src/localization.rs) and [input mapping](../crates/gana_runtime/src/input.rs).

Verify multiple scripts, plural fallback and remapping through the packaged settings UI.

## V1-27

The audit identifies separate device budgets and gaps in aggregate accounting.
Record peak CPU, GPU and transient estimates during a representative traversal,
including recovery after pressure. See audit B13 to B18 and B33 to B35.

**Needs verification.** Structured diagnostics, crash hooks and viewport timings exist. The reference-world performance and recovery gate needs recorded target runs. See [diagnostics](../crates/gana_runtime/src/diagnostics.rs), [crash reporting](../crates/gana_runtime/src/crash_report.rs) and [viewport profiling](../crates/gana_editor/src/viewport_profile.rs).

Inject a load failure and frame spike, capture reports and enforce measured regression budgets.

## V1-28

**Open G03.** The Windows package smoke covers a small scene with a graph and box body. The example tree contains assets and has no complete open-world showcase project. See [package fixture](../crates/gana_editor/src/player_export.rs) and [examples](../examples).

Build the showcase from a clean checkout, launch it outside the editor and record platform, recovery and performance evidence.

## V1-29

**Open G01.** The editor UX architecture identifies full keyboard traversal and DPI scaling as open. Native text rendering and individual keyboard shortcuts are present. See [editor accessibility plan](editor-ux-architecture.md) and [native editor](../crates/gana_editor/src/windows.rs).

Complete core tasks with keyboard-only navigation at multiple scales and contrast settings.

## Follow-up order

- Extract the standalone player boundary and establish native runtime entry points.
- Connect the player to the production renderer and compare reference captures.
- Load a streamed world through the packaged player and verify traversal and persistence.
- Expose vegetation profiles and density editing in the scene, with undo and reload.
- Add tiled heightmap import to the editor and verify seam edits and collision.
- Extend typed asset browsing and reimport to the supported content kinds.
- Connect material, graph and animation authoring to saved runtime data.

Then qualify networking, accessibility, team and release workflows on the supported targets. Reorder work when a measured dependency requires it.

Reassess each gate as its implementation changes. The [release catalog](v1-release.json) remains the source of gate status and target-specific evidence.
