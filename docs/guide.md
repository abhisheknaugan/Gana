# Gana guide

For planned release requirements and acceptance criteria, see the [version-one scope](v1-scope.md). This guide describes controls available in the current editor.

Select an object and open its material inspector to edit Emission R, G and B from 0 to 1. The surface remains visible without direct light. Save the scene to keep the override. Static glTF emissive and occlusion textures are imported automatically using UV set zero. Emissive textures multiply the emission factor. Occlusion affects ambient lighting. Viewport bloom is enabled by default on supported Windows OpenGL hardware. Press Ctrl+P and run Toggle viewport bloom to compare it with the direct preview. Choose Edit post processing in Ctrl+P to adjust the bloom threshold from 0.1 to 8 and strength from 0 to 2. Choose FXAA low or high to soften jagged edges, or Off for direct edges. Render scale accepts 0.5 to 1 and changes the internal world resolution while editor UI stays at native resolution. Fast, Balanced and Quality apply combinations of bloom, FXAA and scale while retaining bloom tuning. Changes support undo and save with the scene. Bloom does not light nearby objects.

In Ctrl+P, choose Edit environment lighting. Adjust the linear sky and ground RGB values, reflection strength from 0 to 4, and the sky background toggle. Daylight, Sunset and Night apply color presets while retaining the background setting. Changes support undo and are saved with the scene. Ambient in Scene lighting controls the strength of the environment contribution. Reflections use the procedural sky and ground, not surrounding objects.

In Ctrl+P, choose Toggle viewport diagnostics to show CPU submission median and p95, internal resolution and estimated post-processing target memory. The overlay also shows delayed GPU world and post-processing times when OpenGL timestamp queries are available. CPU percentiles use the last 120 frames. Target memory is an estimate and excludes total GPU memory. The overlay is session-only.

For repeatable rendering measurements, build the Windows release editor and run `--viewport-profile` from the repository root. Save its output and compare runs with `python tools/compare_viewport_profiles.py baseline.txt candidate.txt`. See the architecture guide for capture commands and measurement limits.

Viewport diagnostics also shows how many objects conservative occlusion removed. The editor uses large opaque built-in cubes as occluders. Launch with `--no-occlusion` to compare the preview with culling disabled.

In Ctrl+P, choose Toggle viewport contact shading to preview screen-space contact darkening. It is off by default and applies only to the editor session. The effect can darken emission and has screen-space limitations. In Edit post processing, adjust Contact preview, Radius and Strength. These controls apply only to the current editor session.

## Getting started

Install the stable Rust toolchain using [rustup](https://rustup.rs/), then run these commands from the repository folder.

```sh
cargo test --workspace
cargo run -p gana_editor
```

On Windows, the editor command opens the native editor window. On other platforms it prints a message explaining the current platform requirement. Core scene tests run on all supported CI hosts.

Press Ctrl+I to import a static glTF, GLB or OBJ model. For the textured OBJ example, keep courtyard.mtl and paving.png beside courtyard.obj. See the asset import guide for supported material fields and limits.

## Vegetation profiles

Place an imported mesh in the scene and select Use mesh as vegetation species
in its Vegetation section. Repeat for each species. Select a terrain to edit
the scene-wide profile, including spacing, density, slope, seed, detail
distances and species weights and scales. Each mesh can be bound once.
Remove a species or clear the profile from the terrain inspector. Changes
support undo and are saved with the scene.

The editor viewport and standalone player generate and render vegetation from
this profile. The editor refreshes placements when terrain or profile settings
change and reports preview errors in the status bar. Select terrain and choose
Paint density or Erase density in Vegetation, then drag on the terrain. Use
Increase terrain brush radius and Decrease terrain brush radius in Ctrl+P to
resize the brush. Esc ends painting. Reset density removes the mask. Strokes
support undo and redo and the world-space mask is saved with the scene. Outside
the authored grid, density remains at its default value.

## Box distance limits

Select a solid box and choose Add distance limit in Collision or search for
Add box distance limit with Ctrl+P. Click the other box in the Scene list.
At least one box must be dynamic. The initial maximum is the current distance
between centers and the minimum is 0.001. Select either box to edit the
minimum and maximum or remove the limit. Press Esc to cancel target selection.
Changes support undo and save with the scene.

Removing a box or its object removes connected limits. Disabling dynamics
or enabling a trigger is rejected when it would invalidate a limit.
Prefab capture and cross-cell world export do not yet support these limits.

## Collision masks

Select an object with a solid box collider. In the Collision section, click
Membership mask or Collision mask and enter up to eight hexadecimal digits.
The default is 0xFFFFFFFF. A pair collides only when each box's mask accepts
at least one membership bit from the other box. For example, membership 0x1
and mask 0x2 can collide with membership 0x2 and mask 0x1. Reset collision
masks restores the default. Changes support undo and save with the scene.
Triggers, character movement, terrain and mesh queries do not use these
box-pair masks.

## Editor controls

| Action | Control |
| --- | --- |
| Select an object | Click it in the viewport or scene list |
| Add a cube | Choose Add, then Cube |
| Add a light or terrain | Choose Add, then the desired item |
| Edit a material color | Select an object, open Material, then choose its color swatch |
| Open project settings or editor preferences | Choose Edit |
| Navigate menus by keyboard | Press F10, then use the arrow keys and Enter |
| Open a tool workspace | Choose Tools or Editors, then the relevant workspace |
| Return to the viewport | Click Scene in the workspace header |
| Show the grid or focus selection | Use Grid or Focus in the viewport header |
| Inspect an asset | Open Content and select an item |
| Resize Content | Drag its upper divider |
| Adjust a numeric property | Drag horizontally, hold Shift for fine adjustment, or click to type |
| Sculpt or paint terrain | Select terrain, open Terrain and choose Sculpt terrain or Paint terrain |
| Add a graph node | Open Scripting, choose a category and select a node in the library |
| Align the viewport | Click an X, Y or Z axis in the upper-right viewport control |
| Move a tool panel | Drag its header, or close it with × |
| Move, rotate or scale | Choose a tool or press 1, 2 or 3, then drag an axis handle |
| Toggle snapping | Click Snap or press G |
| Show a hint | Hover over a toolbar or panel control |
| Move the panel dock | Drag the :: grip beside Assets |
| Resize the dock | Drag the divider between the dock and viewport |
| Show or hide panels | Ctrl+Shift+D |
| Hide one panel | Click x in its header |
| Restore one panel | Ctrl+P, then search Toggle scene panel or Toggle inspector panel |
| Dock Inspector separately | Ctrl+P, then search Dock inspector left or Dock inspector right |
| Float Inspector | Ctrl+P, then search Float inspector and drag its title |
| Detach Inspector | Ctrl+P, then search Detach inspector window |
| Find a command | Click Search or press Ctrl+P, then type |
| Import a mesh | Click Import in the Scene panel or press Ctrl+I |
| Refresh an imported mesh | Select an instance, then search Reimport source with Ctrl+P |
| Find a moved source file | Select an instance, then search Relink source with Ctrl+P |
| Watch indexed files | Search Watch indexed project assets after indexing |
| Review changed files | Search Review project asset changes |
| Clear change notices | Search Dismiss project asset changes |
| Stop watching | Search Stop project asset watch |
| Review affected scene sources | Search Review affected scene sources after reviewing changes |
| Reimport affected scene sources | Search Reimport affected scene sources and confirm |
| Cancel scene reimport | Search Cancel scene reimport to discard pending results |
| Index all project models | Open asset folder, then search Index all project models |
| Cancel background indexing | Search Cancel project indexing to discard staged changes |
| Index a project model | Open asset folder, click a model, then search Index focused project model |
| Inspect model dependencies | Search Inspect project dependency impact after indexing |
| Find affected models | Search Inspect file dependency impact and choose an indexed project file |
| Save or load the asset index | Search Save project asset registry or Load project asset registry |
| Save an index to another file | Search Save project asset registry as |
| Inspect source files | Select an instance, then search Inspect source dependencies with Ctrl+P |
| Generate a mesh LOD | Select an imported mesh, then search Generate mesh LOD |
| Adjust the switch distance | Search Increase LOD distance or Decrease LOD distance |
| Remove the LOD switch | Search Remove LOD chain |
| Browse project models | Ctrl+P, search Open asset folder, then choose a folder |
| Return to project models | Ctrl+P, search Show project assets |
| Rescan the folder | Ctrl+P, search Refresh project assets |
| Save a prefab | Select a hierarchy root, then search Save selection as prefab |
| Place a prefab | Ctrl+P, search Place prefab and choose a `.gana-prefab` file |
| Sync a linked prefab | Select a member, then search Sync prefab with Ctrl+P |
| Revert local overrides | Search Revert prefab overrides |
| Apply overrides to the file | Search Apply prefab overrides to file |
| Place an imported mesh | Open Assets and click a mesh |
| Set a parent | Select the child, press P, then click the parent in Scene |
| Remove a parent | Search for Clear parent |
| Edit properties | Click a name or transform field, type and press Enter |
| Edit scene lighting | Click Light in the inspector header or search for Scene lighting |
| Fly the camera | Hold the right mouse button and use WASD, Q and E |
| Look or zoom | Drag with the right mouse button or use the mouse wheel |
| Focus selection | F |
| Duplicate or delete | Ctrl+D or Delete |
| Undo or redo | Ctrl+Z or Ctrl+Y |
| New, open or save | Ctrl+N, Ctrl+O or Ctrl+S |
| Save as | Ctrl+Shift+S |

Use Ctrl+P to search for Dock panels left, Dock panels right or Reset panel layout. The Scene and Inspector panels can be hidden independently. Search for Dock inspector left or Dock inspector right to place Inspector separately. Join inspector to scene restores the shared dock. Float inspector opens a movable panel inside the editor. Its position is saved on exit. Detach inspector window opens a separate Windows window. Close it to return Inspector to the dock. The editor remembers its bounds and detached state. Dock position, width and visibility are restored when you reopen the editor.

Escape cancels an active field edit, transform drag, dock move or resize. Scenes use the versioned `.gana` format.

Snapping uses 1 unit for movement, 15 degrees for rotation and 0.1 for scale. In command search, use the arrow keys to select a result and Enter to run it.

Scene indents show parent and child objects. Set parent and Clear parent preserve the world pose. Search Set parent keep local or Clear parent keep local to keep local transforms instead. A world-preserving operation is rejected if the transform cannot be represented accurately. Press Esc to cancel parent selection. Duplicate and Delete include the selected object's children and can be undone.

The inspector shows local transforms for children. The move tool uses world axes. Scenes saved by the earlier editor are upgraded when opened and saved in the new format.

To try the importer, press Ctrl+I and select `examples/assets/pyramid.gltf` from the repository. Press F to focus the selected mesh. Imported geometry is stored in the scene file, so it can be reopened without the source file.

Try `examples/assets/smooth-sphere.gltf` with Ctrl+I, then press F to preview smooth shading. The normal-map example is `examples/assets/normal-quad.gltf`. Try `examples/assets/metallic-roughness-quad.gltf` for packed material maps. Select an object and open Material to edit its appearance. PNG base-color, normal and metallic-roughness textures are supported with limits. Animation and skinning are not imported. See [asset import](asset-import.md) for limits, cache behavior and supported inputs.

Scene lighting controls the direction toward the light, its intensity and ambient brightness. Changes can be undone and are saved with the scene. Use Reset in the Light panel to restore the defaults.

Directional shadows appear automatically on objects and the editor grid. In the Light panel, switch Shadows on or off and choose Low, Med or High quality. Low uses less shadow memory. Add a second cube and move it near the first to try them. These settings are saved with the scene and support undo.

Windows developers also need the Visual Studio C++ build tools and Windows SDK. See [Windows development](windows-setup.md) for setup and build commands.

## Project layout

| Folder | Purpose |
| --- | --- |
| `crates/gana_core` | Shared scene data and engine foundations |
| `crates/gana_editor` | Editor application |
| `crates/gana_assets` | Asset import and conversion |
| `docs` | Development plans and design decisions |
| `.github/workflows` | Automated Rust checks |

## Current milestone

The viewport prototype includes camera navigation, selection, transform controls, snapping, command search, basic undo and redo, and scene save and load. The production graphics backend and standalone runtime remain open.

See the [architecture](architecture.md) for system boundaries and the full development sequence. The [roadmap](roadmap.md) tracks planned systems and the [editor design notes](editor-design.md) cover interface guidelines.

The [open-source survey](open-source-survey.md) lists candidate libraries and references, their licenses and integration tradeoffs.

## Contributing

Run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` before submitting a change. Keep changes focused and update the documentation when behavior changes.

## License

Gana is released under the [MIT license](../LICENSE).

The viewport label shows visible and total objects. The preview skips drawing objects outside the camera frustum. Shadow maps still include off-screen casters.

Run `cargo test --release -p gana_editor visibility_benchmark -- --ignored --nocapture` to compare CPU bounds tests on a synthetic scene.

For a hierarchy benchmark, run `cargo test --release -p gana_editor hierarchy_benchmark -- --ignored --nocapture`. It measures build and query costs on a synthetic scene.

LOD preview uses a 10% distance band to reduce flicker near a switch. The switch remains visible until fading is implemented.

On Windows, run `cargo run -p gana_editor -- --buffer-smoke-test` to compare buffered and immediate rendering. The preview falls back to immediate drawing when buffers or shaders are unavailable.

Run `cargo run --release -p gana_editor -- --buffer-bench` on Windows to compare indexed and immediate preview rendering on a synthetic scene.

The Windows preview automatically instances repeated imported meshes. Run `cargo run -p gana_editor -- --instancing-smoke-test` to compare rendering paths. Run `cargo run --release -p gana_editor -- --instancing-bench` to measure a synthetic scene.

The preview reuses unchanged instance transforms. Use `--instancing-unshadowed-smoke-test` to check the unshadowed path on Windows.

The Windows preview also batches repeated shadow casters. Use `--shadow-buffer-smoke-test` to compare the shadow path and `--shadow-buffer-bench` in a release build to measure rebuilds.

The Windows preview uses three directional shadow cascades with distance blending. Run `cargo run -p gana_editor -- --cascade-smoke-test` to check shadows at three distances.

Use `cargo run --release -p gana_editor -- --cascade-bench` to measure stationary and moving shadow cache costs on Windows.

The Windows preview now uses GGX metallic-roughness direct lighting and filtered shadow comparisons. Run `cargo run -p gana_editor -- --pbr-smoke-test` to check material changes.

Use `--uniform-smoke-test` and `--uniform-bench` to check and measure preview uniform caching on Windows.

Adjust Exposure (EV) in the Light panel to control preview brightness. Scene files preserve the setting.

The preview includes world-oriented sky and ground ambient lighting. Use `--environment-smoke-test` to check it on Windows.

Use Light > Point lights to edit local lights. Run `--point-light-smoke-test` to check color and radius falloff on Windows.

Selected point lights show their radius in the viewport. With the Light panel open, click a light center to select it. Drag Move to position it across the ground plane, Height to raise or lower it, or the axis handles for individual directions. Drag Radius to change its range. Escape cancels the drag. Snapping and undo work for both edits. Run `--local-light-bench` in a release build to measure the preview.

Use Light > Spot lights or search for Add spot light. Edit the position, color, intensity and radius in the inspector. Show cone settings to edit direction and inner and outer half angles in degrees. Select a light center in the viewport to use Move, Height and Radius. The selected spot displays its outer cone. Use Aim at selection in cone settings to point it at the selected object. Run `cargo run -p gana_editor -- --spot-light-smoke-test` on Windows to check the preview.

Scenes can hold up to 4096 point lights and 4096 spot lights. The Windows preview selects up to four visible-influence lights of each type. When the scene exceeds that budget, the viewport shows the selected counts. Additional overlapping lights are omitted in the preview. Local shadows and clustered lighting remain pending. Run `cargo test --release -p gana_editor light_selection_benchmark -- --ignored --nocapture` to measure CPU selection.

## Terrain tools

Click + Terrain in the top bar. With a terrain selected, use Raise, Lower, Smooth or Flatten in the viewport toolbar. Click or drag over the terrain to apply a brush. Radius - and Radius + resize it while sculpting. Choose Paint to select Base, Grass, Soil or Rock color layers. Click or drag to blend colors. Select a layer, then use Layer image to import a PNG up to 256 by 256 pixels. Clear image restores its color. Images are embedded in the scene. Tile - and Tile + adjust the shared repeat count from 1 to 16. Click Done or press Esc to leave editing. Each stroke supports undo and redo.

Import heightmap creates terrain from a binary PGM file. Export heightmap writes the selected terrain as 16-bit PGM. Dimensions must be between 2 and 257 samples per side. External files without Gana comments use one-unit spacing and heights from 0 to 100. PGM files contain heights only; scene files also save paint layers.

Run `cargo run -p gana_editor -- --terrain-smoke-test` on Windows to compare the viewport before and after sculpting, painting and layer image changes.

## HLOD and audio zones

Select a root with an imported mesh and children, then search Create HLOD from selected root. Select a member and search Bake selected HLOD proxy to combine its static geometry. Save both the scene and HLOD document. Toggle HLOD preview to compare the distance switch. Baking currently retains all source triangles.

Select an object and choose Audio in the Inspector header to attach or replace a WAV, set playback start, looping, spatial playback and bus, and edit gain, pitch and distance. Preview audio auditions one pass at the authored gain and pitch without spatial positioning. Stop preview stops playback. Use embedded clip to attach an existing scene clip, or Next clip to cycle through embedded clips while preserving the emitter settings. Unused clips are removed when switching. Remove audio detaches the clip. Use Back to return to object properties. The same page is available through Edit selected audio inspector in command search.

Select an object and use Add beside Audio zone in the Inspector to attach a reverb zone. Remove clears it. The viewport shows the selected zone's inner and outer radii. Edit the radius, wet level and feedback fields in the Inspector. Use Expand selected audio zone or Contract selected audio zone to change its radius. The zone affects the listener as it enters the area during play. Reverb changes blend over 20 milliseconds by default to soften transitions.

Bake selected HLOD proxy includes descendant groups. Bake all HLOD proxies replaces up to 64 proxies in one undo step after confirmation. Cancel HLOD bake discards pending results after the current group finishes. If you edit the scene during a bake, run it again after it finishes. Reimport offers to rebuild affected proxies and their ancestors using full-detail geometry. Save the scene and HLOD document afterward.

Use Bake simplified HLOD proxy to reduce a group's triangles where a safe reduction is available. A failed reduction leaves the scene unchanged. Save the scene and HLOD document after baking.

For a selected audio zone, search Edit audio zone inner radius, outer radius, wet level or feedback. Enter a value and press Enter to apply it. Invalid values leave the zone unchanged.

For terrain scatter, use Increase scatter variation and Decrease scatter variation to vary copy size and rotation. Change scatter seed selects a different repeatable arrangement. Copies are positioned against the terrain after scaling.

## Scene particles

Select an object and search Toggle selected particle emitter to add or remove an effect. Toggle particle autostart controls whether it emits when Play begins. Edit particle emission rate, Edit particle capacity and Edit particle seed accept values in command search. Press Enter to apply. Play shows camera-facing quads. These edits support undo. Select FX in the inspector to open Setup, Motion and Color. Click a value to edit it, then press Enter to apply. Invalid values are rejected and edits support undo. Prefabs preserve particle settings on placement. Linked instances preserve local particle overrides during sync and restore source settings on revert.

## Water waves

Use Add water surface to create water. Select it and run Toggle selected water wave preview to see the scene's waves. Choose gentle, rough or flat water in Ctrl+P. Increase or decrease water wavelength scales the wavelengths together. Rotate water waves positive or negative turns their directions by 15 degrees in the local XZ plane. Choose a wave preset first if the scene is flat. Wave edits support undo and also affect Play.

Use Select next water wave to cycle through the scene's waves. The status bar shows the selected wave number. Add scene water wave and Remove selected water wave change the count. Edit water wave amplitude, wavelength, speed, direction or phase accepts a value when you press Enter. Direction uses degrees in the local XZ plane and phase uses radians. The scene supports up to 16 waves.

Select a water surface and click Water at the top of the inspector, or search Show water wave inspector. The panel provides presets, wave selection, add and remove controls, preview and numeric fields. The wave field is shared across the scene.

Pause freezes the selected water preview. Step advances it by 1/60 second while paused. Resume continues playback. These controls leave the scene unchanged.

Windows water refracts the visible opaque scene beneath it. Position opaque objects below the surface to see the distortion. Transparent objects and off-screen geometry are not included in the refraction.

Foreground depth checks reduce color bleeding around water edges. Intersections and steep surfaces can still show artifacts.

Windows water can reflect visible opaque objects using screen-space depth. Reflections fade near the viewport edge and fall back to the environment when no hit is found.

The viewport Performance, Balanced and Quality presets use 8, 12 and 16 water reflection samples. Lower budgets can miss more reflected detail.

To check the authored camera marker on Windows, run cargo run -p gana_editor -- --scene-camera-smoke-test. The test compares viewport pixels with and without the marker.

Use Capture camera sequence key in Ctrl+P to record the current view. Move the view and capture again to add another second. Preview camera sequence midpoint samples the track. Save camera sequence and Load camera sequence save or reopen a standalone .gana-camera file. The sequence is separate from the scene file.

Use Preview camera sequence at time to scrub in seconds. Edit last camera key time and Edit last camera key field of view change the final key after validation. The viewport applies the sampled field of view.

Toggle camera sequence playback in Ctrl+P to preview the track in the editor. Playback restores the previous view on completion or when toggled off. Play mode stops the preview. The preview applies the sampled field of view and roll.

Add cinematic marker at preview time creates a named cue on the camera track. Edit last cinematic marker name or time and Remove last cinematic marker in Ctrl+P. Marker times must stay within the camera sequence. Loading or clearing a camera sequence clears its temporary markers.

Save cinematic timeline and Load cinematic timeline in Ctrl+P use .gana-cinematic files containing the camera keys and markers. Loading validates the whole file before replacing the editor track. Standalone camera loads clear markers.

Play cinematic timeline in Ctrl+P starts a play session using the authored track. Crossed markers appear in the status line. Stop cinematic camera returns to the player camera. Stop Play ends the session. The final cinematic pose holds until the camera is stopped.

On Windows, cargo run -p gana_editor -- --cinematic-smoke-test compares rendered viewport pixels at two cinematic times. It checks the OpenGL error state.

Edit last camera key roll degrees in Ctrl+P rotates the final key around its forward axis. Values from -180 to 180 degrees are accepted. The key position and forward direction remain unchanged.

The Windows cinematic smoke test also compares separate roll and field-of-view changes at a fixed camera position. Run cargo run -p gana_editor -- --cinematic-smoke-test.

Select camera key number in Ctrl+P uses a one-based index and moves the preview to that key. Edit selected camera key time, field of view or roll degrees, or remove the selected key. Time edits preserve key order and at least one key must remain.

Edit selected camera key X, Y, Z, yaw degrees or pitch degrees in Ctrl+P to adjust the selected pose. Yaw accepts -180 to 180 degrees and pitch accepts -90 to 90 degrees. Orientation edits preserve roll.

Cinematic playback emits markers at time zero on its first positive advance. Seeking emits no markers and suppresses the initial cue. Loop boundaries emit the end markers followed by the next loop's zero-time markers.

Scene format 44 supports an optional embedded cinematic document. Older scenes load without one.

Runtime integrations can call PlaySession::start_scene_cinematic to start an embedded timeline. A scene without a timeline returns an error. Playback does not start automatically.

Use Bind cinematic timeline to scene in Ctrl+P after authoring a track. Save the scene to preserve it. Edit scene cinematic timeline loads it for changes. Bind again to save changes. Play scene cinematic timeline previews the saved binding.

Add graph play scene cinematic in Ctrl+P creates a graph action. Connect an execution event to it and bind a cinematic timeline to the scene. Each execution restarts the timeline.

Export playable game validates the embedded cinematic before creating the game folder. A graph can start the saved timeline in the exported scene.

Select cinematic marker number in Ctrl+P uses a one-based index. Edit selected cinematic marker name or time and Remove selected cinematic marker affect that marker. Loading a timeline selects its first marker.

Edit cinematic duration sets the total track length in seconds. Preview cinematic at time can sample the final held pose after the last key. Markers can be placed during the hold. Duration must cover all keys and markers.

Add graph cinematic marker event runs its connected actions for every crossed cue. Run graph cinematic marker previews the event in the graph editor. The event currently has no name filter.

Select a cinematic marker in the track editor and use Add graph selected cinematic marker event to listen for its name. Recreate or update the graph node after renaming the cue. Run graph cinematic marker previews the selected name.

Runtime integrations can encode and decode a LocalizationCatalog using the gana-localization format. Translations preserve Unicode and named placeholders.

Scene format 45 can contain a localization catalog. Older scenes load without a catalog.

UI nodes can carry a localization key. UiTree::localize applies a catalog and locale, returning the number of missing keys. Missing entries use the authored label or button text.

PlaySession::set_locale switches translations during play. PlaySession::translate resolves messages with an optional plural count. A scene without a catalog rejects locale changes.

Open or save .gana-localization files in Ctrl+P. Bind localization catalog to scene copies the current catalog. Edit scene localization catalog restores it. Select a UI label or button and use Edit UI translation key. Bind the UI document and save the scene.

In Ctrl+P, edit localization locale, key and text, then Set localization entry. Cycle localization plural form selects the form to edit. Cycle localization plural rule sets the current locale's rule. Load or Remove localization entry operates on the current locale, key and form. Edit localization fallback locale sets the catalog fallback.

Set the current localization locale and use Preview UI localization in Ctrl+P. The preview reports missing keys. Clear UI localization preview restores authored text. Preview uses a catalog snapshot, so refresh it after editing translations.

Export playable game validates the embedded localization catalog before creating the game folder. The exported scene retains its catalog and UI keys.

Set the localization locale in Ctrl+P, declare it in the catalog, then use Add graph set selected locale. Connect the action to an execution output and bind the catalog to the scene.

List templates with python tools/new_project.py --list-templates or describe one with --describe-template localized_ui. Preview files with python tools/new_project.py DEST --name demo --template localized_ui --dry-run. Remove --dry-run to create the project, then run cargo run in DEST to see the UI click switch the active language.

Run python tools/package_game.py verify PACKAGE.zip to verify the manifest and file hashes. Use inspect PACKAGE.zip for verified file metadata, compare OLD.zip NEW.zip for release changes, or unpack PACKAGE.zip NEW_DIRECTORY to extract into a new directory. These commands do not run the packaged game.

Unpacking on POSIX systems restores executable permissions for the single binary in bin. Asset permissions are not copied from the archive. Package paths must be distinct after Unicode normalization and case folding.

Set GANA_CRASH_REPORT_DIR to a local folder before starting the editor or exported player to record panics. Set GANA_CRASH_BACKTRACE to 1 to include a backtrace. Reports can contain paths and error messages.

Call SessionHost::tick regularly to collect disconnect and leave events. A heartbeat at or after the timeout is rejected. Reconnect before the grace deadline.

Run cargo run -p gana_runtime --bin gana_headless -- SCENE [TICKS] for a bounded headless simulation. The default is 600 ticks. This command does not accept network clients.

For each authenticated peer, call SnapshotSender::begin, then pump as transport acknowledgements free space. Deliver reliable fragments to SnapshotReceiver::receive and return its acknowledgement to the sender.

Use ServerPeers::admit_authenticated only after external authentication and address verification. Poll regularly to collect messages and expiry events. The current UDP framing has no cryptographic authentication or encryption.

Call ServerPeers::pump_snapshot for each connected client, then pass its reliable acknowledgement to SnapshotSender::acknowledge. Keep one sender per connection generation.

Decode NetworkInput from authenticated client messages and feed it to that connection's InputInbox. Call tick once per server simulation tick and acknowledge processed_sequence in authoritative state.

Use advance_network_tick with the frame returned by InputInbox::tick. The server supplies the tick rate; clients do not supply elapsed time.

Create a PlayerAuthority for a single scene player, feed decoded NetworkInput values and call tick at 60 Hz. The returned PlayerState includes the processed input sequence.

Convert a PlayerState to PlayerSnapshot and encode it for transport. Decode and validate it before applying movement state for reconciliation.

Use PlayerPrediction::predict to obtain the input to send. Pass newer decoded PlayerSnapshot values to reconcile with the same movement step used for prediction.

The predicted_player_reconciles_over_udp_server test demonstrates the input, authority, snapshot and reconciliation flow over loopback UDP.

Create a MultiplayerWorld with the scene colliders, join players by ID, feed each player's NetworkInput and call tick at 60 Hz. WorldStep returns per-player snapshots and shared events.

WorldStep::interacting_players lists players who pressed interact on that tick. Generic On interact graph events run once per press.

Set each player's view using MultiplayerWorld::set_view_direction before processing an interaction. Without a view, only the generic interaction event runs.

Encode PlayerCommand for directional interactions. Decode it and call MultiplayerWorld::receive_command for the authenticated player.

Bind MultiplayerServer, admit externally authenticated clients, poll regularly and call tick at 60 Hz. Poll again to flush queued snapshots. The server currently sends each client its own movement state.

Use RemotePlayerSample::from_snapshot to build remote batches. Encode and send batches as unreliable messages. Player removal requires a separate roster update.

Decode RemotePlayerBatch, apply it to RemotePlayerTracks, then sample at the desired server time in seconds. Remove tracks when roster updates report departure.

After tick, call send_remote_players with the recipient and visible player IDs. Decode remote batches separately from the recipient's own PlayerSnapshot.

Apply reliable RemoteRosterEvent messages to RemoteRoster, then apply unreliable RemotePlayerBatch messages. Call send_remote_players again on later ticks to retry pending roster changes.

Run cargo run --release -p gana_runtime --example multiplayer_world_bench -- PLAYERS TICKS for the synthetic shared-world CPU benchmark.

Enable player blockers with MultiplayerWorld::set_player_collisions or MultiplayerServer::set_player_collisions. Spawn characters without overlap.

Moving box blockers are sampled once per shared tick for consistent player collision queries.

Use MultiplayerServer::peer_stats to inspect a connected player's packet counts, retransmissions, pending reliable messages and measured RTT.

Bind MultiplayerClient with the verified server address and session ID, queue sequenced commands, and call poll with monotonic time. Use its roster for remote poses.

After reconnecting, create a fresh client and restart command sequences at one.

Use send_predicted with the shared movement step to queue the same quantized input that the local prediction buffer records. Reconcile newer snapshots through PlayerPrediction.

Set the client's keepalive interval below the server session timeout. Poll regularly to send idle control packets.

Call MultiplayerServer::remove_player after a verified logout to release the slot immediately. Interest rosters update on their next delivery pass.

Wrap the server in MultiplayerRunner to advance at 60 Hz with bounded catch-up. Poll networking separately and inspect the returned tick events and dropped time.

The loopback prediction test demonstrates sending predicted inputs and reconciling returned authoritative snapshots.

A delayed server poll sends the latest queued player snapshot instead of every intermediate snapshot.

Remote state queued before a later interest update is replaced with the latest visible set.

A connection must send fresh packets to remain active. Replayed duplicates do not keep it alive.

Opaque repeated meshes can be instanced when their material overrides match. Selected and transparent objects retain their individual drawing paths.

Run cargo run -p gana_editor -- --instancing-material-smoke-test to compare material override batches against individual rendering on Windows.

Replaced mesh bounds are reflected in viewport culling without moving the object.

The Windows occlusion smoke test compares built-in and static mesh occluders against unculled rendering. Textured meshes, terrain and water are excluded as occluders.

The occlusion smoke test also compares play-mode output with culling disabled.

Viewport diagnostics show culled objects, occlusion sources and projected mesh triangle counts.

Dense opaque untextured meshes use a bounded triangle sample for occlusion. The diagnostics count triangles examined.

Run cargo run -p gana_editor -- --instancing-cube-smoke-test to compare built-in cube batches with individual draws on Windows.

The cube instancing smoke test compares both shadow and viewport output against individual draws.

Run cargo run -p gana_editor -- --instancing-cube-bench for alternating warmed cube draws with synchronized p50 and p95 frame timings. Use a release build for performance comparisons.

Viewport diagnostics show submitted instances and draws, including shadow submissions. Counts reset for each viewport draw.

The cube instancing smoke test also checks that removing scene objects releases their instance buffers.

Capture the instancing benchmark output and run python tools/extract_benchmark.py log.txt sample.json. Compare samples with python tools/compare_benchmarks.py baseline.json sample.json. For repeated runs, use python tools/summarize_benchmarks.py --machine LABEL run1.json run2.json. See docs/benchmark-workflows.md for budgets and comparisons.

Benchmark comparisons require matching nonempty workload metadata and accept UTF-8 files with a Windows byte-order mark.

In character preview, choose Retarget glTF and open a character with skeletal animations. Gana adds its skeletal clips as session takes using exact, case-sensitive joint names. The status line reports the number of matching joints. Review the result in Takes and export individual clips as needed. Morphs and root translation are not transferred.

Retarget + root also transfers translation from the single matching root using unit scale and identity alignment. It rejects missing or ambiguous root matches.

A .gana-retarget map starts with gana-retarget-map 1 on its own line. Each following line contains a source joint name, a tab and the target joint name. Names are case-sensitive.

Use joint map opens a .gana-retarget file and then a glTF character. The mapped joints must exist in both rigs. This editor action preserves target translations.

Save map template writes a .gana-retarget file for the current rig. Edit the source column to match the other character, then choose Use joint map to import its animations.

Save face and Load face write and read .gana-face expression files. Loaded weights override matching morph targets during playback. Undo and redo restore expression changes.

Edit face opens a paginated list of morph targets. Select a target and use - or + to adjust its weight. Reset restores that target's animated weight, and Clear removes all facial overrides. Click Close to dismiss the panel.

After adjusting facial weights, seek to a time and choose Key face take. The new take contains the keyed weights and clears live overrides. This requires a skeletal take. Export clip currently exports skeletal animation only.

Save morph exports the selected take's morph animation as .gana-morph. Load morph creates a session take paired with the selected skeletal animation. Clear live facial overrides before loading or saving. Target names must match.

Save take and Load take exchange .gana-take files with skeletal and facial tracks together. Key or clear live facial overrides first. The destination must match the skeleton and morph target names.

Compare saved HDR and display captures with the [render capture validation tool](render-capture-validation.md).

For checklist evidence reports and comparisons between catalog snapshots, see the [progress workflows](progress-workflows.md).
