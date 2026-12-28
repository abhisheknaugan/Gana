# Editor UX architecture and research

## Purpose

Gana's main editor is a working authoring environment. The viewport, scene hierarchy, assets, contextual properties and specialized editors share selection and undo. The project launcher and splash screen are outside this work. The runtime remains usable without the editor.

This document separates current behavior from proposed work. The [command inventory](editor-command-inventory.md) lists all command-search entries and proposed homes. It is a placement audit, not evidence that every command already has a dedicated control.

## Research

Reviewed on 2026-12-26. Sources describe public interfaces and workflows. Forum posts are individual reports, useful for identifying friction and insufficient to establish frequency.

| Reference | Observation | Gana decision |
| --- | --- | --- |
| [Unreal Editor interface](https://dev.epicgames.com/documentation/unreal-engine/unreal-editor-interface) and [Details Panel](https://dev.epicgames.com/documentation/unreal-engine/details-panel?application_version=4.27) | Selection drives component properties. The panel groups fields, supports property types, filtering and favorites. | Put object properties and collision in a vertical contextual panel. Give specialized tools a route from the relevant section. |
| [Unreal project settings](https://dev.epicgames.com/documentation/unreal-engine/project-settings-in-unreal-engine) | Searchable project configuration has its own window. | Keep project defaults separate from personal editor preferences and scene properties. |
| [Unity Inspector](https://docs.unity3d.com/Manual/UsingTheInspector.html) | Scene instances and project assets expose different settings. Multiple inspectors can be docked and locked. | Make ownership explicit. Inspect a mesh source separately from its scene instance. Consider independent pinned inspectors after the shared selection workflow is reliable. |
| [Godot editor introduction](https://docs.godotengine.org/en/stable/getting_started/introduction/first_look_at_the_editor.html), [project settings](https://docs.godotengine.org/en/stable/tutorials/editor/project_settings.html), [inspector extension](https://docs.godotengine.org/en/stable/tutorials/plugins/editor/inspector_plugins.html) | Context changes the toolbar and inspector. Property controls can be extended. Project settings have categories. | Use typed field editors and context-specific sections. Keep tool commands near the work they affect. |
| [CRYENGINE asset system](https://www.cryengine.com/docs/static/engines/cryengine-5/categories/23756813/pages/26873096), [editor windows](https://www.cryengine.com/docs/static/engines/cryengine-5/categories/23756813/pages/26873098) | Asset editors integrate with a shared asset system and dockable tools. | Reuse the asset browser and editor frame. Avoid one independent window implementation per asset type. |
| [Guerrilla's Decima overview](https://www.guerrilla-games.com/decima) and [GDC tools discussion](https://www.guerrilla-games.com/read/guerrilla-gdc-2024) | Public material describes discipline-oriented authoring, shared graphs and large-world workflows. Exact internal layouts are not public here. | Reuse graph interaction patterns across domains and keep tools in the context of the world. Do not assume undocumented internal layouts. |
| [Unity workflow discussion](https://discussions.unity.com/t/multi-column-project-inspector/1706209) and [navigation discussion](https://discussions.unity.com/t/will-unity-editor-ever-have-a-back-button/1522767) | Users describe selection changing while browsing assets and difficulty returning to earlier locations. | Preserve an explicit target when inspecting assets. Plan pinning and navigation history with clear target labels. |
| [Unreal transform precision discussion](https://forums.unrealengine.com/t/how-can-i-make-small-very-detailed-movements-of-objects/320509) | Participants discuss precise movement and dragging values. | Support direct entry and horizontal dragging, with a fine adjustment modifier. Keep the operation undoable. |

## Information architecture

| Surface | Owns | Entry |
| --- | --- | --- |
| Scene hierarchy | Objects, selection, parenting, named folders and scene sections | Scene tab and viewport selection |
| Details | Selected instance properties, transform, collision, material overrides, audio, zones and particles | Selection in the hierarchy or viewport |
| Content | Reusable embedded meshes and project models, source metadata and placement | Content toolbar button, select an asset, double-click to float Details |
| Materials | Color picker, surface factors and emission for the selected instance | Materials workspace or Details |
| Lighting | Scene sun, environment, point lights and spot lights | Lighting workspace |
| Audio | Emitter editing and preview | Audio workspace or Details |
| Effects | Render settings, particles and water | Effects workspace |
| Vegetation | Bind scene meshes as species. Edit placement, detail distances, weights and scales, and paint, erase or reset density from the terrain inspector | Distant shadow coverage and caching |
| Terrain | Sculpt, paint and terrain tools | Terrain workspace |
| Scripting | Scene graph, node library, connections and play actions | Scripting workspace |
| Project settings | Defaults for the project | Edit menu |
| Editor preferences | Local editor behavior | Edit menu |
| View and Window | Viewport display and panel layout | Menus and toolbar |
| Command search | Complete fallback command catalog | Ctrl+P |

Scene lighting is scene-wide. Point and spot lights currently have their own scene arrays and workspace controls. They are not represented as ordinary mesh objects. Per-object visual graphs are planned and the current graph belongs to the scene.

## Ownership and implementation

- `gana_core` owns serialized scene data and validation. Runtime execution belongs to `gana_runtime`. UI state stays in `gana_editor`.
- `details.rs` constructs contextual rows and resolves shared hit geometry. Its state contains search, section folding, scroll and the selected embedded mesh identity.
- `editor.rs` owns editing, checkpoints and scene mutation. Collider changes validate the candidate scene before a checkpoint and assignment. Asset metadata is read-only. Instance material edits create an override.
- `render.rs` draws the same row model used by input. Clipping limits rows to the available panel height. `windows.rs` handles mouse capture, wheel and keyboard input. The detached inspector uses the same geometry contract.
- `editor_chrome.rs` owns workspace navigation and settings surfaces. `dock.rs` owns panel geometry and persisted layout. Specialized editors reuse the existing scene editing functions.
- `ui_text.rs` renders bundled Inter regular and medium through Windows GDI into a bounded texture cache. Text is pixel aligned and supersampled before upload. Section headings use medium weight, values and labels use regular. The Windows fallback is Arial.

## Interaction contract

Select an object to inspect it. Expand or collapse sections and scroll the panel. Search filters property names and section names while typing. Enter commits the search and Escape cancels editing. Click a numeric value to type. Drag horizontally to preview a new number in the field and release to apply. Hold Shift for finer steps. Values are validated by the existing edit path. Each completed drag makes at most one scene checkpoint. The viewport updates after release. Text fields remain available for exact values.

Select an embedded mesh to inspect its read-only metadata. Place in scene creates an instance. Double-clicking the mesh floats the inspector. Source data and instance overrides have different lifetimes. Imported project files still use the project import workflow. Scene instances belong in the hierarchy. Tools and Editors expose authoring workspaces from the menu bar, with command search for less frequent actions.

The base-color swatch opens the HSV picker. Surface emission controls the glow of a material and is folded separately from the optional particle emitter component. Terrain uses its own layer workflow. Optional audio and particle attachments are available under Add components. Material surface factors show a restrained fill and numeric properties support horizontal dragging, Shift for fine adjustment and exact typing.

Use compact, content-sized rows, restrained neutral surfaces, no decorative shadows and minimal icons. Preserve the scene's natural colors. Use medium weight for section names and regular weight for properties. The custom Windows frame owns the title and window controls. Full DPI scaling, keyboard traversal and screen-reader support remain open.

## Docking direction

The Scene hierarchy and Details can occupy separate side docks or share a vertically split dock. Details can float, detach or dock in the bottom area. The resizable Content drawer stays outside the viewport and can be hidden. Workspace panels follow the pointer while dragged. Layouts persist locally. The redesigned layout uses a new versioned file so previous layout data remains untouched.

The next docking milestone needs a general layout tree with horizontal and vertical splits and tab groups. The current layout supports the specific arrangements above, and specialized workspace panels still overlay the viewport. General stacking, arbitrary tabs and insertion previews remain open. Keep the viewport visible and update its projection and picking bounds when the layout changes.

During a drag, render the actual panel at the pointer offset. Show a separate, subtle insertion preview for tab, split or bottom targets. Commit the layout only on release. Escape restores the original layout. Dropping beside an existing panel must preserve both panels. Save and restore the layout with validation and offer Reset Layout. Test resizing, narrow windows and cancellation across all targets.

## Feature placement and delivery

| Area | Available now | Further work |
| --- | --- | --- |
| Object and transform | Name and individual transform axes, undo, viewport gizmos | Multi-selection, reset per property and mixed values |
| Collision | Box creation/removal, trigger, dynamics, dimensions, mass, restitution, friction, buoyancy, box distance limits, membership and collision masks, mesh ray collider where valid | Collision visualization, named layers and richer shapes when supported by the runtime |
| Material | Instance factors, emission, color picker and material workspace | Persistent shared material asset editor and explicit override management |
| Audio | Attach WAV, gain, pitch, distances, loop and spatial flags, preview workspace, zones | Mixer routing view and richer asset preview |
| Particles | Attach emitter, editable settings, preview and specialized workspace | Group settings by emission, motion, appearance and expose presets |
| Lighting | Scene, sky, point and spot controls in Lighting | Unified light selection and in-viewport light picking improvements |
| Terrain | Sculpt and paint workspace with existing tools | Brush presets, contextual shortcut hints and direct access to advanced operations |
| Scripting | Scene graph, categorized node library and connections | Object-owned graphs and reusable behaviors with runtime persistence |
| Effects | Render, particle and water workspaces | Clearly separate scene-wide effects from object components |
| Assets | Embedded mesh metadata, selection and placement, project indexing and imports | Source-specific editors, dependency navigation, thumbnails and pinned inspection |
| Settings | Project environment defaults and local camera preferences | Searchable settings categories, reset and additional persisted options |

## Delivery sequence

1. Contextual inspection and typography. Deliver shared rows, search, folding, scrolling, collision controls, direct entry, numeric drag, mesh inspection and regular/medium text. Verify scene undo, invalid values, clipping and all docking modes.
2. Property infrastructure. Introduce stable property descriptors with type, range, units, reset and ownership. Move specialized panels to shared controls incrementally. Add keyboard focus traversal and visible focus.
3. Navigation and discoverability. Add contextual create actions, favorites, selection history and pinned inspectors. Promote commands from the inventory only when their surface is implemented and tested. Measure whether common tasks can be found without command search.
4. Dedicated editors. Provide asset-owned material and audio editing, graph ownership and independent tool windows with clear save boundaries. Use the same docking and undo contracts.
5. Accessibility and validation. Add scalable UI metrics, high contrast, keyboard-only workflows and accessibility integration. Test at common display scales and window sizes, measure input latency and texture cache use, and conduct task-based usability checks.

## Verification

Run the Rust workspace checks and Windows editor smoke tests. Compile the inventory generator with Rust and run it from the repository root with `--check` after changes to commands. Regenerate without that flag when the command table changes. Test object selection, collision validation, undo and redo, search, scrolling, dragging and detached panels. Visual review is still needed at different DPI settings and window sizes.
