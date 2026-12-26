# Editor coverage register

Read this with the [placement plan](editor-placement-plan.md), [source inventory](editor-capability-inventory.md) and [command inventory](editor-command-inventory.md). This register describes the checked-in editor and the proposed UI home. A source file can contain infrastructure or runtime APIs with no authoring surface. An existing command may only work with a compatible selection.

| Area | Existing access | Planned UI home or gap |
| --- | --- | --- |
| Animation / Character | Character preview opens through command search and a glTF file picker. | Content Browser character action, dedicated preview with clip, skeleton, event, face and retarget sections. State-machine authoring needs verification. |
| Audio / Sources | Selected audio inspector, WAV attach and preview commands, audio zone actions. | Audio workspace and contextual Details. Mixer routing needs a dedicated integration review. |
| Cinematics / Timeline | Camera and cinematic commands, scene binding and playback. | Timeline bottom dock and camera/marker tracks. Verify direct track editing and save boundaries. |
| Content / Import | Project model import and source inspection. Importers and audit tools cover additional formats. | Content Browser import dialog with type-specific settings and validation results. |
| Content / Pipeline | Project registry, indexing, watch and dependency commands. | Content Browser jobs and dependency views. |
| Delivery / Command line | Headless commands exist outside the editor. | File / Export and read-only reports where appropriate. CLI existence does not establish an editor action. |
| Editor / Animation | Character preview is a specialized editor mode. | Open from character assets and preserve the scene selection on return. |
| Editor / Content | Registry, reimport and player export commands. | Content Browser and File / Export. |
| Editor / Graphs | Scene graph editor and node commands. | Scripting workspace with a searchable node library. Object-owned graphs need a data and UI review. |
| Editor / Interface | Scene Details, dock controls and editor chrome. | Shared panel registry, contextual properties, persistent layouts and keyboard access. |
| Editor / Rendering | Viewport rendering, display diagnostics, preview helpers and shader infrastructure. | View / Rendering and diagnostics. Internal renderer implementation details stay out of the UI. |
| Editor / Scene | Hierarchy, viewport, selection, transforms, menus and native window. | Scene and Details docks, Create menu, viewport gizmos. |
| Editor / Terrain | Terrain toolbar, sculpt and paint commands. | Terrain workspace with generation, dimensions, layers, paths and scatter. |
| Editor / UI | UI tree and canvas editing. | UI workspace with selected element properties and preview. |
| Editor / World | World bundle preview and HLOD tools. | World workspace with source selection, preview and bake progress. |
| Effects / Particles | Selected particle inspector and preview commands. | Effects / Particles with emission, motion and appearance sections. |
| Engine / Foundation | Runtime clocks, memory, jobs and diagnostics are largely internal. | Window / Diagnostics for supported measurements. Keep implementation-only details out of authoring. |
| Extensions / Plugins | Plugin API and host infrastructure. | Project Settings / Extensions when a real enablement contract exists. |
| Gameplay / Behavior | Scene graph actions and validation, with broader behavior APIs in runtime. | Scripting / Behavior and live debugging. Verify document ownership and persistence before enabling editors. |
| Gameplay / Navigation | Terrain navigation build, clear, save and load commands. | World / Navigation. Agent, crowd and perception inspection need integration. |
| Localization / Catalogs | Catalog and scene binding commands, UI localization preview. | Localization workspace with locale, keys, fallback and plural settings. |
| Networking / Multiplayer | Runtime endpoints, sessions, replication and prediction. No network entry in the command inventory. | Play / Multiplayer and Window / Network Diagnostics. Launching clients, emulation and online services require separate verification. |
| Physics / Collision | Box collider and mesh-ray controls, dynamics and physics debug commands. | Details / Collision and View / Physics. Additional solver queries need a real preview source. |
| Rendering / Geometry | Mesh import, LOD and HLOD commands. | Asset Details / Geometry and World / HLOD. |
| Rendering / Lighting | Scene, environment, point and spot light controls. | Lighting workspace with selectable light entries and contextual properties. |
| Rendering / Materials | Material factors and texture-related APIs. | Details / Material and source material editor. Shared asset editing needs verification. |
| Rendering / Viewport | Camera, post processing, grid and diagnostics commands. | Viewport controls and View / Rendering. Runtime-only rendering settings need explicit ownership. |
| Scene / Data | Scene file operations, prefab actions and undo. | Scene dock, Content Browser and File. Save external asset changes explicitly. |
| Scene / Play | Play, pause, step and stop commands. | Play toolbar and play options. Networked launch remains separate work. |
| UI / Authoring | UI editor and node commands. | UI workspace with tree, canvas and property groups. |
| World / Streaming | World preview, export and cell-size commands, plus headless tools. | World / Cells, Streaming and Changes. Audit and patch reports need editor integration. |
| World / Terrain | Heightmap import/export, generation, sculpt, paint, paths, scatter and navigation commands. | Terrain workspace with a creation form, validated dimensions and contextual tool settings. |
| World / Vegetation | Core profiles, density and runtime streaming APIs. Scene scatter commands provide a narrower workflow. | World / Vegetation with profile and density editors after persistence and preview review. |
| World / Water | Water creation, wave editing and preview commands. | Details / Water and Effects / Water. |

## Terrain resolution evidence

The [heightfield implementation](../crates/gana_core/src/terrain.rs) limits each field to 257 samples per side. The [editor creation action](../crates/gana_editor/src/editor.rs) creates a 33 × 33 field. The [layer bake](../crates/gana_core/src/terrain_maps.rs) uses 256 × 256 output in this baseline. These are independent dimensions.

The [tiled heightmap implementation](../crates/gana_core/src/terrain_pgm.rs) and [terrain import command line](../crates/gana_assets/src/bin/gana_terrain_import.rs) support splitting larger heightmaps subject to tile and input limits. The editor's [heightmap import](../crates/gana_editor/src/windows.rs) uses the single-field decoder. A 512 × 512 source is therefore a candidate for tiled import, not a supported single-field creation preset. A proposed form must validate the input and show the tile grid, spacing and resulting workload before applying.

For example, a 512 × 512 source with a maximum tile side of 257 needs a 2 × 2 grid. The shared border samples leave the final tile on each axis with 256 samples. The UI should preview this layout before import.

## How to keep this register current

For each new workflow, record the actual entry point, selection requirements, editable owner, persistence and a task test. Update the module map when files move or are added. Regenerate both inventories and run their checks. Mark a UI route as available only after its interaction and save behavior have been tested.
