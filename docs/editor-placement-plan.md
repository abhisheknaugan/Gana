# Gana editor placement plan

## Scope and evidence

This is the UI design plan for the current engine. It changes no runtime behavior. The baseline is the checked-in source at the time of this audit. The [source inventory](editor-capability-inventory.md) maps 305 Rust source files to 34 proposed groups and indexes 3,551 public declaration names counted per file. The [command inventory](editor-command-inventory.md) lists 415 existing command-search entries and their proposed homes. These counts describe source and commands. They do not count completed features or prove that all APIs are available to users.

The [coverage register](editor-coverage-register.md) records current access and gaps for every route group. The [reference study](editor-reference-study.md) records the external research. The module map is maintained in [editor-module-map.tsv](editor-module-map.tsv). Each source file needs a route. The inventory generator checks for missing or stale files. Source declarations may be internal, unexported or runtime-only. A source index cannot establish a usable editing workflow by itself.

## Placement rules

1. A scene instance owns its transform, components and overrides. Selecting it shows these in Details. Selecting a source asset shows its import settings and references.
2. Double-click opens the appropriate asset editor when one exists. Otherwise show a truthful preview or metadata and explain what is missing. Never silently create an instance.
3. The viewport remains central. Scene and Details occupy side docks. Content Browser, output, timelines and diagnostics use a resizable bottom area. Users may move, split, tab, float and restore panels as those capabilities are implemented.
4. The main toolbar contains frequent global actions and Play. Creation lives in a searchable Create menu and context menu. Individual primitive buttons do not occupy permanent toolbar space.
5. Each tool exposes its settings when active. Show common settings first, then expandable advanced groups. Search finds both tools and properties. Preserve keyboard focus, selection, scroll and undo boundaries.
6. Project Settings stores project defaults. Editor Preferences stores user-local choices. Scene settings belong to the scene. Runtime diagnostics are transient. Make ownership visible before editing.
7. Never expose an engine API as an enabled control unless the selected target and operation are supported. Planned and runtime-only capabilities receive a documented integration task.

## Placement hierarchy

The following trees describe intended navigation. **Existing** means an entry or editor is present in source, with the limits noted. **Integration** means a runtime capability exists but the proposed editor workflow needs work. **Future** means the workflow or underlying data contract is not established by this audit. No future feature is a claim of implementation.

### Scene and object editing

- Scene dock
  - Hierarchy, selection and parent relationships
    - Select parent, reparent, duplicate, delete, focus
    - Local and world transform operations
  - Visibility and filtering
- Details dock
  - Object
    - Name, transform, mesh and material overrides
    - Collision
      - Box dimensions, trigger, dynamics, mass, friction and restitution
      - Mesh ray collision where supported
    - Audio, particles, water and other supported attachments
- Create menu
  - Geometry
    - Cube and imported mesh placement
  - World
    - Terrain and water
  - Lighting
    - Point and spot lights
  - Camera
    - Scene camera from the current view
- Existing scene actions and contextual Details are the starting point. Component composition, multi-selection and richer collision visualization need separate integration work. Do not promise every collider shape in Details.

### World and terrain

- World workspace or selected terrain editor
  - Create and import
    - Flat terrain with dimensions and spacing
    - Heightmap import and export
    - Tiled import and seam checks
  - Generate
    - Noise
      - Seed, amplitude, wavelength
      - Octaves and persistence are core settings that need an editor control
      - Preview, apply and undo
  - Sculpt
    - Raise, lower, smooth, flatten
      - Brush radius and strength
  - Paint
    - Base, grass, soil, rock
      - Layer image, clear image and tiling
      - Normal and roughness layer APIs require surface integration
  - Paths
    - Draw, finish, cancel and remove point
      - Width and terrain shaping
  - Vegetation and scatter
    - Place selection on terrain
      - Count, radius, slope, spacing, variation and seed
    - Vegetation profiles, density and streaming are runtime/core capabilities with additional authoring surfaces to design
  - Terrain navigation
    - Build, clear, save and load preview
  - Terrain diagnostics
    - Chunk LOD, seams, collision and residency
- Existing commands cover basic generation, sculpt, paint, paths, scatter and heightmap import. Some parameters are only increment/decrement commands. Direct dimension selection, a unified generation form and broad diagnostics require UI work.
- Resolution matters
  - The default Add Terrain action creates a 33 × 33 heightfield.
  - A single HeightField currently accepts at most 257 samples per side. This limit is enforced in core.
  - The checked-in layer-map bake uses 256 × 256 output. Texture resolution and heightfield samples are different quantities.
  - Tiled heightmap APIs and the terrain import CLI can split larger inputs into fields. The editor's heightmap import also supports tiled PGM and projected GeoTIFF inputs.
  - A 512 × 512 heightfield cannot be created as one current field. Use the tiled import workflow for larger sources and show the workload before applying. It must not advertise an unsupported single-field preset.

### Animation and characters

- Content Browser
  - Character source
    - Open character preview
      - Clip selection and playback
      - Timeline, loop range and animation events
      - Skeleton and joint selection, pose keys and interpolation
      - Morph and facial controls
      - Retarget source, map, root and save
      - Character take selection, editing and import/export
  - Animation assets
    - Clip details and references
- Existing character preview opens a glTF character through a file picker and already contains substantial playback, editing and retarget controls. Make that entry visible in the browser and Tools. A reusable asset-owned editor and direct opening from indexed character assets need integration.
- Animation state machines, transitions, blending, root motion, IK, foot planting and animation LOD have runtime code. Design a state-machine workspace with state and transition selection, parameter controls and live preview. Only expose supported data operations. A complete authoring and persistence path remains to be verified.
- Generic objects do not each need an animation graph. Show animation controls when the object has a compatible animation target. Keep scene logic and animation state graphs distinct.

### Networking and multiplayer

- Play menu
  - Local play
  - Multiplayer test
    - Session mode, client count and launch options
    - Per-instance role and stop controls
    - Network emulation settings
- Window / Diagnostics
  - Network
    - Session and peers
    - Traffic, RTT, retransmissions and pending reliable messages
    - Replication and prediction diagnostics
- Project Settings / Networking
  - Optional module and validated project defaults where a persisted setting exists
- Existing runtime code includes UDP transport, sessions, authoritative multiplayer world and server/client endpoints, snapshots, replication, prediction, remote players and counters. The current editor command inventory has no network or multiplayer entry. These proposed surfaces require editor integration. Local multi-instance launching, authentication, online discovery and emulation must be assessed individually. The server APIs require caller-provided authentication and verified addresses. Do not represent them as a complete online service.

### Gameplay and visual scripting

- Scripting workspace
  - Scene graph
    - Events, values, logic and actions
      - Add nodes, connect, validate and run
      - Undo, redo and save or load
    - Contextual target selection
  - Behavior tools
    - Behavior documents, state machines, checkpoints and debugging
- Existing scene graph editor and command library cover a set of typed actions. Runtime behavior documents and machines have additional APIs. A visual editor for every behavior or object is not established. Plan ownership, serialization and validation before adding object graph tabs.
- Scene / Navigation
  - Navigation preview
    - Build from terrain, save, load, clear
  - Agents and perception
    - Agent routes, crowd and perception diagnostics
- Navigation preview commands exist. Agent and perception authoring and live debugging need separate UI mapping.

### Materials, lighting and rendering

- Details / Material
  - Instance override
    - Base color picker, opacity, roughness, metallic and emission
  - Source material
    - Texture references, slots and dependency inspection
- Materials workspace
  - Selected target and editable factors
  - Shared asset editor and override management require further integration
- Lighting workspace
  - Scene lighting
  - Environment and sun
    - Sky, ground and reflection controls
  - Point lights
    - Create, select, edit and delete
  - Spot lights
    - Create, select, aim, edit and delete
- View / Rendering
  - Grid, diagnostics and viewport display
  - Post processing
    - Bloom, anti-aliasing and render scale
  - Quality and performance
    - Adaptive resolution and contact shading where supported
  - Geometry and HLOD
    - Mesh LOD generation and proxy baking
- Existing commands and workspaces cover several of these controls. Light arrays have their own controls in the current editor. A unified selectable light component is an integration task. Renderer APIs do not imply every setting has a viewport control.

### Physics

- Details / Collision
  - Shape
    - Box, dimensions and supported mesh ray collision
  - Body
    - Static or dynamic, trigger, mass, friction and bounce
  - Water interaction
    - Buoyancy and drag where supported
- View / Physics diagnostics
  - Collision visualization and query results
- Existing collision commands and contextual properties cover basic editing. Rigid solver, sweep and query APIs have a wider scope than the current editor. Expose diagnostics only when the preview can provide valid data.

### Audio, effects and water

- Audio workspace
  - Selected emitter
    - WAV attachment, playback, gain, pitch, range, looping and spatial settings
  - Audio zones
    - Selected zone properties
- Effects workspace
  - Particles
    - Selected emitter, preview, restart, burst and parameter groups
  - Water
    - Waves, amplitude, speed, direction and preview
  - Decals
    - Projector, size, tint and baking actions
- Existing controls and commands provide partial authoring. A mixer, routing graph, asset-owned audio editor and dedicated particle asset editor need their own integration checks.

### UI, localization and cinematics

- UI workspace
  - UI tree and canvas
    - Panels, text, images and layout
      - Position, size, padding, gap, color and visibility
  - Preview
    - Localization preview and reset
- Localization workspace
  - Catalog
    - Locale, key, text, fallback and plural rules
  - Scene binding
- Cinematics workspace
  - Timeline and camera sequence
    - Keys, interpolation, markers, playback and save/load
  - Scene binding
    - Edit, play and remove cinematic
- Existing UI editor and command actions support parts of these flows. Consolidated timelines, clear source ownership and linked asset editing are integration work.

### Content, assets and project

- Content Browser
  - Project folders and indexed assets
    - Filter by type, search, select, inspect and open
    - Import, reimport, relink and dependency impact
  - Mesh and prefab
    - Place, generate LOD, save prefab, sync and review overrides
  - Registry
    - Index, cancel, save, load and watch changes
- File
  - New, open and save scene
  - Export playable game
- Edit / Project Settings
  - Project-owned defaults and enabled modules
- Edit / Editor Preferences
  - User-local navigation, display, key bindings and layout
- Existing project registry, scene operations and settings pages are starting points. New settings require actual persistence and a clear scope. Launcher and splash remain outside this main-editor plan.

### World streaming and production diagnostics

- World workspace
  - World catalog and cells
    - Export index or bundle, open preview
  - Streaming
    - Residency, loading, memory and traversal metrics
  - Changes
    - Patch and layer validation, history and audit
- Window / Diagnostics
  - Output and jobs
    - Progress, cancellation and errors
  - Performance
    - Frame timing, memory, loading and budget evidence
- World preview and export commands exist. World audit, traversal, patch and other CLI tools have broader capabilities. Surface read-only reports first where the runtime supports them. Do not imply the existing editor can edit every world operation.

### Engine, extensions and delivery

- Window / Diagnostics
  - Engine status, jobs and crash reports
- Project Settings / Extensions
  - Enabled plugins and their declared capabilities
- File / Export
  - Build and package output
- Existing plugin APIs, diagnostics, packaging and headless tools are primarily infrastructure. A plugin manager and full release dashboard are proposed surfaces. Keep sensitive paths and machine-specific details out of shared reports by default.

## Extensibility contract

Maintain a registry of UI entries with stable IDs, parent IDs, label, search synonyms, target kind, ownership, supported actions and capability status. A route may contain other routes. Avoid fixed arrays of top-level tabs as the only discovery mechanism. New extensions should register a category or contextual section without changing the editor shell.

Each proposed entry should identify its source module or command, prerequisites, data owner, open action, save or undo boundary and an acceptance test. Separate the route registry from presentation so menus, search, context menus and docks use the same definitions. Validate duplicate IDs, missing parents, cycles and unsupported actions. Persist layout references by stable IDs and recover gracefully when a plugin is absent.

The source TSV is the initial placement register. It is documentation data, not a runtime plugin registry. Implement the editor registry only after reviewing this map.

## UI delivery roadmap

| Phase | Deliverable | Exit evidence |
| --- | --- | --- |
| 1 | Review inventory, resolve ambiguous ownership and record missing surfaces | Every source file mapped, every command assigned a proposed home, documented limitations |
| 2 | Add editor-only route descriptors and validation | Tests for IDs, hierarchy, missing targets, search and capability state |
| 3 | Connect browser, Create, menus and Details to shared routes | Existing working actions reachable without command search, selection and undo preserved |
| 4 | Expose terrain creation and generation settings, then character asset opening | Validated dimensions and tile limits visible, clip and target ownership clear |
| 5 | Integrate specialized authoring surfaces | Material, audio, UI, animation, scripting and cinematic task tests pass |
| 6 | Add network and world diagnostics where supported | Real runtime data shown with clear unavailable states and bounded refresh |
| 7 | Integrate multiplayer play controls and remaining advanced surfaces | Explicit integration tests for each supported mode and clear gaps for unsupported modes |
| 8 | Harden docking, accessibility and visual consistency | Keyboard navigation, DPI, resize, drag, layout recovery and user task tests pass |

These phases are ordered by dependencies. Each batch should deliver a usable workflow and update the placement evidence. Review the map when new capabilities appear. No phase authorizes changes to engine behavior without a separate request.

## Acceptance tasks

- Create terrain, see its actual dimensions and limits, generate hills, edit a layer and undo.
- Open a character from content, scrub a clip, inspect the skeleton and save supported edits.
- Find networking from Play or Diagnostics and distinguish available runtime data from unimplemented launch controls.
- Select an object and inspect collision, material and attached audio without changing source assets accidentally.
- Find a feature through its normal context, then through search, and return to the previous selection.
- Add a new registered tool under an existing category without modifying the editor frame.
