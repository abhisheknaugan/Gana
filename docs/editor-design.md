# Editor design

Select Environment in the scene outline to add a reflection probe in Details.
The same panel edits its position, influence box, clip distances and resolution.
Changes support undo and scene saving. Run the scene in the Windows player to
see the captured static mesh reflections. The editor viewport preview remains
open.

Environment lighting opens Weather timeline for editing cyclic weather keys.
Select a key to preview its cloud cover, visibility and surface wetness.
Previous, Next, Add, Remove and Off manage keys with undo. Hour values range
from 0 to below 24. Rain and snow intensities must sum to at most one.

Environment lighting includes Cloud coverage from 0 to 1. Changes support undo
and are saved with the scene. Zero clears the procedural cloud layer.

Open Environment lighting and select Height fog to edit the fog color, density,
base height and falloff. Density zero disables fog. Edits validate before
commit and support undo. The settings are stored with the scene and apply
to shaded geometry in the Windows player.

Select a PNG in the content browser to build a color, normal or data virtual
texture from its inspector. Choose a new output folder name. The editor builds
the page pyramid in the background and reports the manifest path on completion.
Existing folders are preserved. Open the asset folder containing the product,
inspect a mesh asset and choose Edit material slot. Each channel can assign a
project-relative manifest or remove its existing virtual texture. Assignments
validate channel usage and support undo and redo. The viewport streams visible
pages into shared GPU atlases and uses resident ancestors while finer pages load.
While initialization runs or if it fails, the background preview path can display
a mip up to 1024 pixels per side. The viewport reports initialization and binding errors.
Scene bundles include referenced virtual products and can be reopened from a
different folder. Export Game includes the referenced products for the standalone
player. Production GPU qualification remains open.

File > Import mesh sections imports large static glTF, GLB and OBJ models as separate scene
objects in one undoable operation. Select any linked section to reimport or
relink the group. The group is updated atomically and preserves instance
transforms. Save large results as a scene
bundle and reopen them with File > Open scene bundle.
Identical mesh sections import as baked instances with a status notice.

The editor's version-one acceptance requirements are defined in the [version-one scope](v1-scope.md). The controls documented below describe the current implementation.

The existing viewport uses the runtime perspective projection and view matrix.
Editor picking is checked against the shared projection at different aspect
ratios and camera roll angles. This does not change the editor layout or controls.
Viewport picking rays use the shared camera lens for integer viewport sizes.

Linked prefabs preserve audio emitters and reverb zones. Sync keeps local
component overrides, while Revert prefab overrides restores the source settings.
Shared clips are reused when their IDs and content match.

Toggle automatic scene reimport in Ctrl+P to opt into importing changes from
the indexed asset watch. Start the project asset watch separately. The setting
lasts for the session. Play mode defers reimport, and completed batches can be
undone separately. Rebuild stale HLOD proxies explicitly after automatic imports.
Disabling automatic reimport cancels its current job and retains applied batches.
Background reimport resolves relative scene links against the open project
folder. Absolute links must also resolve inside that folder.
Sectioned models are imported and applied as groups. Changed section counts,
stale links and protected HLOD proxies leave the group unchanged.
After successful scene reimport, indexed models are checked and their dependency
graphs refreshed in the background. A model that no longer produces the applied
mesh or matching section fingerprint is skipped. Refreshes queue behind an active index job and merge repeated
requests for the same path. The registry still requires an explicit save.

The material inspector exposes linear RGB emission alongside base color, roughness and metallic factors. Editing a field creates an undoable object override across all material slots.

Imported emissive and occlusion textures remain attached to their source material slots when an object factor override is applied.

Edit environment lighting opens a separate inspector page for sky and ground colors, reflection strength, background visibility and three presets. Edits are undoable and persist in the scene.

The Windows viewport previews HDR bloom and tone mapping. Toggle viewport bloom and Edit post processing are available in command search. The post-processing inspector exposes bloom, FXAA, render scale and quality presets with scene undo. The world is composited before editor UI so the controls remain at native resolution. The effect stays behind the editor panels and scene UI.

Viewport post-processing targets follow device dimensions. If allocation fails,
the viewport uses direct rendering and retries after a short cooldown.

Toggle viewport diagnostics enables a compact overlay with CPU submission timings, delayed GPU world and post-processing timings where available, internal resolution and estimated target memory. It stays outside scene data and is hidden during exported player rendering.

Toggle viewport contact shading enables a session-only preview of depth-based contact darkening. It is off by default and excluded from play and player rendering. Edit post processing exposes the contact toggle, radius from 0.1 to 2 world units and strength from 0 to 2. These settings stay in the editor session and do not change the scene.

The editor should be easy to understand and leave most of the screen for the viewport.

## Appearance

- Use black backgrounds and white text.
- Avoid gradients and decorative effects.
- Use generous spacing and readable type.
- Keep the 3D scene in its natural colors.

## Interaction

- Show only the panels needed for the current task.
- Use clear labels, tooltips and keyboard shortcuts.
- Make selection and keyboard focus visible.
- Provide undo for scene edits.
- Keep advanced settings available without crowding the main view.

## Current layout

Open asset folder scans a folder into the catalog. Open Content from the toolbar or View menu to browse it. The Scene outline stays in the sidebar.

Folder discovery runs on a cancellable worker. The status shows entries scanned
while the editor remains responsive. A completed scan replaces the catalog in
stable path order. Failed scans preserve the previous catalog. The browser still
keeps the completed catalog in memory.
Browser search reuses matching source indices while the query and catalog
remain unchanged. Scrolling and selection reuse the results. Scene assets
continue to reflect edits immediately.
The editor keeps model and media entries in separate catalogs without copying
model paths between them.

In Project view, click a model to focus it and inspect its source metadata. Use Import or place model in Details to import or place it. Search Index focused project model to record its source and declared dependencies. Inspect project dependency impact shows the focused model's dependencies and affected assets. Inspect file dependency impact lets you choose an indexed file inside the project folder. Save project asset registry and Load project asset registry persist the index explicitly. Save project asset registry as writes a separate file when the original has changed externally. Registry changes are tracked separately from scene undo. Index focused project model runs on the editor thread. Index all project models runs in the background and reports progress. Cancel project indexing discards staged changes. A finished batch keeps successful updates and reports failed models. Save the registry explicitly to persist the results.

Watch indexed project assets starts an optional background metadata watch. Review project asset changes lists changed files and affected assets. Dismiss project asset changes clears the notices. Stop project asset watch stops monitoring. Changes require two stable polls, normally about six seconds after detection begins. Index or reload the registry to refresh the watched file list. Review affected scene sources lists matching scene links for changed indexed models and their dependencies. Reimport affected scene sources runs up to 32 linked sources in the background with progress, then applies successful changes together with scene undo. Missing or changed links are skipped. Reimport can remove generated LOD chains and invalidate HLOD proxies, which must be rebuilt. Saving remains explicit.

Save selection as prefab captures the selected object and its children. Place prefab inserts a linked copy at the origin and selects its root for moving. Both commands are available through Ctrl+P. Placement supports undo and redo.

Select any linked member and search Sync prefab to refresh it. Local name, child transform, mesh, material and collider changes are preserved. Revert prefab overrides restores those properties from the file. Apply prefab overrides to file writes the selected instance's changes after confirmation. Scene undo cannot reverse the file write. The editor also checks files automatically while idle. Toggle prefab auto sync disables or enables this for the session.

The Windows main editor prototype draws its own title bar, window controls, menu bar and compact toolbar. The frame supports dragging, resizing and maximizing through Windows window management. The viewport sits between the Scene and Inspector panels when space permits. Existing dock layouts can still be saved.

File contains scene operations and asset import. Add contains primitives, lights, terrain, water and scene camera creation from the current view. View controls panel visibility and the grid. Tools opens materials, lighting, audio, effects and terrain. Editors opens scripting, character preview, UI, localization, cinematics and navigation. Window controls inspector docking. Edit contains project settings and editor preferences. Press F10 to navigate menus with the arrow keys and Enter.

Project settings currently choose the environment for new scenes and are saved under `.gana/project-settings` in the working directory. Editor preferences save camera movement speed under the user's local application data. Scene lighting remains independently editable and is saved with each scene.

The viewport header provides Grid and Focus controls. Open specialized workspaces from Tools and Editors. Click Scene in the workspace header to return to the viewport. Tool workspaces open compact panels that can be dragged by their headers or closed. Lighting has Scene, Sky, Points and Spots sections. Effects has Rendering, Particles and Water sections. Select an object in Scene to edit its material, audio or particle properties. Terrain sculpting and painting controls live in the Terrain workspace.

The Scripting workspace exposes a categorized node library beside the graph. Select a node in the library to add it, drag node headers to arrange the graph and click ports to connect them. The graph currently belongs to the scene. Object interaction and visibility nodes can reference selected scene objects. The sun intensity action accepts a number from 0 to 8 during play. Per-object graphs and dedicated audio and local-light actions remain open.

Controls and graph nodes use rounded corners and pixel-aligned text. The Windows process uses per-monitor DPI awareness to avoid bitmap scaling. Full interface scaling across monitors remains open. The viewport axis control aligns the camera to an axis when clicked.

Details displays searchable, collapsible and scrollable properties for the selected object. Collision, material, audio and particle controls appear in their respective sections. Drag a numeric field horizontally and hold Shift for fine adjustment. Release applies the edit. Click to enter an exact value. The material color picker creates an undoable override. Embedded mesh metadata is read-only and placement is explicit. Double-click a mesh or project model to float Details.

The text renderer uses bundled Inter regular and medium through Windows text rasterization. The [Inter project](https://github.com/rsms/inter) distributes the font under the SIL Open Font License in `crates/gana_win32/assets/fonts/LICENSE.txt`. Regular has SHA256 `40D692FCE188E4471E2B3CBA937BE967878F631AD3EBBBDCD587687C7EBE0C82` and Medium has SHA256 `97AD806F526E41546D46365BB3A393145F75B7B1568913DB74549AD8B8DBA872`.

The Content drawer lists reusable project models and embedded mesh assets. It opens on request from the toolbar or View menu. Select an asset to inspect it in Details. Scene instances stay in the hierarchy. Ctrl+P opens command search.

See the [editor UX architecture](editor-ux-architecture.md) for research, ownership, interaction rules and the remaining delivery sequence. The [command inventory](editor-command-inventory.md) records proposed homes for the full search catalog.

The initial editor scene contains a small editable terrain with a procedural sky, clouds and sun. The grid can be enabled from View. The launcher, splash screen, project browser, full keyboard focus traversal and display scaling remain future work.

Command search opens a compact panel over the viewport. Results match command names and shortcuts. Arrow keys, Enter, Escape and clicking a result are supported. Snapping is a visible toolbar toggle with a keyboard shortcut.

The Scene list indents children. Select a child and press P, then click its new parent in the list. Escape cancels the operation. Clear parent is available in command search. The inspector labels child transforms as local. Set parent and Clear parent preserve the world pose. Search Set parent keep local or Clear parent keep local to preserve the local transform instead. If the world pose would require shear or a singular parent, the operation reports an error and leaves the scene unchanged.

The Scene outline includes Terrain, Lighting and Environment sections. Lighting
lists point and spot lights. Adding a light reveals it in the outline and selects its editable Details. Use the plus beside Scene to create a named folder.
Drag a root object or local light onto a folder to move its outline entry.
Double-click a folder to rename it. Select a folder and use plus to create a
nested folder. Command search also offers folder creation, moving, removal and
deletion. Folder edits support undo and preserve object transforms. Deleting a
folder keeps its contents and moves them to the parent folder or scene root.

The Light button in the inspector header opens scene lighting. Direction, intensity and ambient brightness can be edited without selecting an object. Enter applies a field, Escape cancels it, and Reset restores the defaults. Scene lighting edits support undo and redo.

Directional preview shadows update automatically as objects or the light move. The editor grid receives a shadow overlay without hiding objects below the grid. The Light panel includes a Shadows switch and three quality buttons. The active quality is highlighted. Both settings support undo and are saved with the scene.

Toolbar buttons show a short hint and shortcut after a 650 ms hover. Moving to another button, leaving the window, clicking or using the keyboard dismisses the hint. Scene, asset, inspector, material and lighting controls also show contextual hints. Hints follow the active panel and disappear over empty space.

The default right sidebar stacks Scene above Details. Select an object or local light to edit its properties below the outline. Drag the divider to resize the sections. Content is a separate bottom drawer. Dock commands and saved layouts remain available for customization. Reset panel layout restores the default.

Select an imported mesh and search Generate mesh LOD to create a reduced mesh and a 20-unit switch distance. Increase LOD distance and Decrease LOD distance multiply the thresholds by 1.5 or its inverse. Remove LOD chain removes the switch and leaves the generated asset in the browser. All three actions support undo. The preview uses a 10% distance band to reduce repeated switching. Transitions have no fade. Shadow maps and picking use the original mesh.

The viewport label shows visible and total object counts. Objects outside the camera frustum are skipped in the main preview. Off-screen objects can still cast shadows.

The preview caches a bounds hierarchy across camera movement. Small object moves refit the affected nodes. Large edits rebuild the hierarchy.

Repeated imported meshes share shadow draws when the driver supports instancing. Offscreen objects can still cast shadows.

The preview automatically adjusts shadow cascades as the camera moves. The existing light quality buttons set the resolution of each cascade.

Material roughness and metallic values affect direct lighting in the viewport. Shadow filtering and bias adjust automatically with cascade resolution.

The Light panel includes Exposure (EV). Edit it from -8 to 8 and press Enter. Exposure is saved with the scene and supports undo.

The Ambient field controls the strength of the preview sky and ground lighting.

Open Light and use Point lights to add or edit local lights. The panel exposes position, RGB, intensity and radius. Next, Add and Remove manage the lights. The same actions are available in command search. Point light edits support undo. The selected light shows a radius guide and center marker in the viewport. Point-light shadows are not yet supported.

With the Light panel open, click a point light center to select it. Drag Move across the ground plane, Height up or down, or the axis handles for individual directions. Drag Radius to resize its range. Escape cancels the edit. Snapping and undo apply to both. Small or offscreen ranges can still be edited in the numeric field.

Spot lights use the same viewport Move, Height and Radius controls. Open Spot lights in scene lighting or use command search. Show cone settings exposes direction and the inner and outer half angles. The outer cone is drawn for the selected light. Numeric edits validate the cone and support undo. Aim at selection points the cone toward the selected object in world space.

When a scene contains more than four point or spot lights, the viewport shows the selected preview counts. The preview selects lights whose influence spheres intersect the view, then ranks them by estimated brightness. Use Next to inspect lights outside the current view.

A focused light takes priority in the preview when its influence intersects the view. This lets you edit its lighting even when other lights fill the preview budget.

Use + Terrain to add terrain. Selecting a terrain shows the sculpt toolbar in the viewport. Choose Raise, Lower, Smooth or Flatten to sculpt. Choose Paint and then Base, Grass, Soil or Rock to blend colors. Use Layer image to import a PNG for the selected layer, or Clear image to restore its color. Tile - and Tile + change the repeat count for all layer images. The viewport shows a white brush ring on hover. Click or drag to stamp the brush. Strokes are grouped into one undo step. Use Radius - or Radius + to resize the brush. Click Done or press Esc to exit. Terrain edits affect the selected instance. Use Erode slopes to relax steep terrain while preserving its outer border. Use Erode tiles to process connected aligned terrain across shared edges. Cancel terrain erosion in command search to discard a running job. Heightmap import and export remain available in command search.

Select an object or hierarchy and search Drop selection to terrain in Ctrl+P. The command places the hierarchy's lowest bounds on the highest terrain under its root, preserving its parent and supporting undo.

Click Play or search Play scene in Ctrl+P to walk on the first terrain in the scene. Use WASD to move, Space to jump and right-drag to look. Press P to pause or resume, period to step while paused and Esc to stop. Losing window focus pauses play. Stopping restores the editor camera and leaves scene edits untouched. General mesh collisions are not yet available in play mode.

During play, press V to switch between first-person and third-person views. Third person shows a wireframe character proxy. The follow camera avoids terrain and solid boxes, including moving boxes.

Select an object and use Ctrl+P to add a box collider, change its size, toggle its trigger setting or remove it. Collider bounds appear in the viewport and edits support undo. Play mode uses scene colliders for character movement.

To simulate an object, add a box collider through Ctrl+P, then choose Toggle dynamic box. Increase or decrease box mass and toggle box bounce from the same search. Dynamic boxes require unrotated leaf root objects with positive scale and no terrain. Play changes only the simulation snapshot. Stop restores the editor scene. Without terrain, Play spawns the character two units above the selected object or the origin.

During Play, box trigger transitions appear in the status bar. Trigger events are generated for dynamic boxes crossing static trigger volumes.

Search Toggle physics debug in Ctrl+P to show all box collider bounds. Trigger bounds are dimmer. Toggle it again to return to showing only the selected collider.

Open Ctrl+P and search for Toggle graph editor to show the canvas. Search for Add graph to place nodes. Drag a node by its header and click an output followed by a compatible input to connect them. Scroll to pan vertically or hold Shift while scrolling to pan horizontally. Select a node and use plus or minus to adjust its value, or Delete to remove it.

Use Ctrl+P to validate, open or save a graph. Graph files use the .gana-graph extension. Use Bind graph to scene to save the current graph and its layout with the scene. Use Edit scene graph to restore it, or Remove scene graph to unbind it. Bind again after editing to update the scene copy. Start and tick events run in the play snapshot. The latest signal appears in the status bar.

Run graph start or Run graph tick highlights the execution nodes from the latest preview. Select Reset graph preview to clear the trace and numeric variables. Data nodes are not included in the execution trace.

The graph canvas has its own undo history. Use Ctrl+Z to undo and Ctrl+Y or Ctrl+Shift+Z to redo. A node drag counts as one edit. Disconnect graph node removes the selected node connections and can be undone.

The graph command search includes subtraction, multiplication, division, Not, And and Or nodes. Division by zero stops the preview or play step without committing partial graph state. Boolean operations evaluate both inputs.

Select a value node and search for Set graph value to enter a number, boolean, variable slot or signal ID directly. Press Enter to apply or Esc to cancel. Invalid entries remain open for correction.

Tick count returns the number of graph ticks since the preview or play session began. Every ticks passes execution on each multiple of its positive interval. After ticks passes execution once the count reaches its interval and on subsequent ticks. Connect these gates after a Tick event for periodic or delayed signals. Edit the interval with Set graph value.

## Scene audio

Select an object and search for Attach WAV to selection. Preview WAV audio plays a file without attaching it. Toggle audio interaction start switches between scene start and interaction, Toggle audio looping repeats the clip, and Toggle spatial audio switches attenuation on or off. Remove selected audio detaches the clip. These scene edits support undo and redo.

An interaction-start emitter needs a box or mesh ray collider on its object. Look at the visible object within three metres and press E in Play. Scene audio pauses with the play session. Embedded clips have a shared scene sample limit.

Use Edit audio gain, Edit audio pitch, Edit audio minimum distance or Edit audio maximum distance to enter a value for the selected emitter. Press Enter to apply or Esc to cancel. Cycle audio bus switches between effects, music and voice. Invalid values leave the emitter unchanged.

Search Export world index to save the current scene object bounds as a .gana-index file. Increase world cell size and Decrease world cell size change the export size for this editor session. Export does not create cell scenes.

Search Export world bundle and choose a parent folder. The editor creates a new Gana World directory using the current cell size. Existing directories are never overwritten. The export runs on the editor thread and may take time for large scenes.

## UI documents

Search for New UI document, Add UI panel, Add UI label or Add UI button. New nodes are added under the selected panel or alongside the selected control. Select next UI node and Select UI parent change the selection. Edit UI text, width, height, offsets, padding, gap and color with the corresponding commands. Cycle UI panel layout switches between overlay, row and column.

Open and save standalone .gana-ui documents with the UI document commands. Bind UI to scene stores a validated snapshot with undo support. After further edits, bind again to update the scene. Edit scene UI restores the scene copy. Bound documents render in the Windows play viewport and standalone player. Click controls with the cursor free, or use Tab to focus and Enter to activate. In the standalone player, Tab releases captured mouse look when a control receives focus. Click empty space to capture mouse look again.

Select a UI button, then search for Add graph UI click event. Connect its execution output to an action and bind both the UI and graph to the scene. Run graph UI click previews the selected button event. The graph value editor can change the button ID.

UI editing opens a visual preview over the viewport. Click a visible node to select it. Toggle UI preview hides or restores the overlay. Changes refresh the preview immediately. The preview uses the current viewport size.

Drag a selected UI node in the preview to change its offset. Escape cancels the drag. Ctrl+Z and Ctrl+Y undo and redo UI document edits while the preview is active. Toggle UI preview off to return to scene undo.

Fill UI width and Fill UI height use the remaining space in a row or column. Edit UI width fraction and Edit UI height fraction accept values from 0 to 1. X and Y anchors apply inside overlay panels. Add UI image from selection uses the first texture of the selected scene mesh. Edit UI image ID accepts a decimal texture content ID.

Select a UI node and use Add graph set UI visibility. Connect a boolean to its input and an event to its execution input. Bind the graph and UI to the scene. A hidden panel also hides its children.

## Hierarchical LOD

Select a root with an imported mesh and at least one child. Search for Create HLOD from selected root. The root mesh becomes the distant proxy, and the root and its children remain visible at close range. Use Toggle HLOD preview to compare the two views.

Select a group member to increase or decrease its switch distance, remove the group or refresh the proxy transform after moving the root. Use Validate HLOD document to check references. Save the HLOD document separately from the scene. Open HLOD document restores it for the current scene.

Game export includes the current HLOD document beside the scene. Dynamic bodies cannot be grouped. Select a group member and search Bake selected HLOD proxy to combine the group's static geometry. The baked mesh preserves materials and textures. Save the HLOD document and scene after baking. Nested groups include their descendants. Baking supports undo.

Select an object and search Toggle selected audio zone to add or remove a spherical reverb zone. Expand selected audio zone and Contract selected audio zone adjust its radii. Zone changes support undo and are saved with the scene.

Search Bake all HLOD proxies to stage up to 64 full-detail bakes in the background. Progress appears in the status bar. Cancel HLOD bake discards staged results after the current group finishes. Changes to the scene or HLOD groups during baking cause the result to be rejected so edits are preserved. A successful batch applies in one undo step. Selected and batch bakes include original objects from descendant groups, independent of child proxy bake order. Failed batches leave the scene unchanged. After reimport, the editor offers to rebuild affected groups and their ancestors.

Search Bake simplified HLOD proxy to combine a group and reduce its triangles using the static mesh simplifier. The command leaves the scene unchanged when no safe reduction is available. The status bar reports the source and result triangle counts.

## Windows smoke tests

Smoke modes request an initial paint even when the editor is launched hidden. This lets automated runs exercise the OpenGL preview and exit without waiting for a visible window. Run `cargo run -p gana_editor -- --smoke-test` for the viewport or use a feature smoke flag such as `--hlod-smoke-test`. A successful exit verifies the checks implemented by that flag.

The object inspector includes an Audio zone section. Add or remove a zone and edit its inner radius, outer radius, wet level and feedback. The selected zone draws two world-space spherical outlines in the editor viewport. Parent transforms move the center. Radius values remain in world units, matching runtime listener blending. The outlines are hidden during play and in exported player views.

During Play, offscreen particle emitters are culled from drawing using live particle bounds. They continue simulating and can reappear when the camera returns.

Enable viewport diagnostics during Play to see the visible particle count and the number of culled emitter batches.

Select an object with particles and search Toggle selected particle preview in Ctrl+P. The selected emitter previews in the viewport even when autostart is off. Toggle again to stop. Scene edits and entering Play stop the preview.

Use Restart selected particle preview to replay the seed or Burst selected particle preview to request 32 particles. Both commands start the selected preview if needed. Capacity limits still apply.

Run cargo run -p gana_editor -- --particle-preview-smoke-test on Windows to verify that the temporary preview changes viewport pixels.

The particle inspector has Preview, Restart and Burst controls below Autostart. Preview toggles the selected emitter. Restart and Burst start a preview if necessary. These controls leave the scene unchanged.

Use Pause and Step in the particle inspector to freeze and advance the selected preview by one 1/60-second tick. Resume continues playback. The same actions are available in Ctrl+P.

Toggle selected particle preview switches to the newly selected emitter when another preview is active. A paused preview stops requesting continuous viewport redraws.

The particle Motion tab exposes inherited emitter velocity from 0 to 2. A value of 1 preserves the previous behavior. Scene format 37 stores nondefault values and older scenes load with 1. New particles and bursts use the scaled velocity.

The particle Setup tab exposes an emission radius from 0 to 10000 world units. Zero preserves point emission and its random sequence. Positive radii sample uniformly within a sphere using the seeded generator. Scene format 38 stores nonzero radii and older scenes default to zero.

Select an imported mesh and search Bake top decal on selected mesh in Ctrl+P. The editor bakes a small dark top-facing decal as a child mesh. It follows the source transform and supports undo. This preset can fail when no facing surface overlaps its projector. Live projection and editing the projector remain open.

Bake decal at view center casts the camera center ray onto the selected imported mesh. The projector is aligned to the view and uses a one-unit square footprint. The bake is stored in the source object's local space and follows its transform. Misses and singular transforms leave the scene unchanged. Projection and surface offset are evaluated in world space.

Use Edit view decal width, height and depth in Ctrl+P to set full world-space dimensions from 0.01 to 1000. Reset view decal size restores 1 by 1 by 0.5. Toggle view decal projector shows the current selected mesh's projection box. These settings stay in the editor session.

Use selected mesh base texture for decals copies the first bound base-color texture from the selected mesh for subsequent bakes. Clear decal texture restores the dark default. The baked mesh retains its texture after the session setting changes.

## Transparent mesh preview

Material alpha below 1 opts a mesh object into a back-to-front, depth-read-only Windows pass. Base-color texture alpha multiplies the material alpha. Textured decal bakes opt in with alpha 0.999. Transparent objects do not cast directional shadows. Sorting uses object bounds centers, so intersecting surfaces and mixed opaque and transparent slots can still show artifacts.

Edit decal red, green, blue and opacity in Ctrl+P to set the next bake's material factors from 0 to 1. Reset decal tint restores the default for the current texture selection. Existing baked meshes retain their values.

Edit decal surface offset and Edit decal minimum facing in Ctrl+P control the next bake's normal displacement and view projection facing threshold. Offset ranges from 0 to 0.1 world units and facing from -1 to 1. Reset decal surface settings restores 0.002 and 0.25. Top bakes use the offset and retain their fixed 0.5 facing threshold.

Freeze view decal projector in Ctrl+P holds its pose while the camera moves. Move decal projector left, right, up, down, forward or backward nudges it by 0.1 world units along its local axes. Bake decal at view center uses the frozen projector on the selected mesh. Release view decal projector returns to camera tracking. The pose is session-only.

Rotate decal projector positive or negative X, Y or Z in Ctrl+P turns a frozen projector by 15 degrees around its local axes. The position stays fixed.

Bake frozen decal projector requires a frozen pose and a selected source mesh. After baking, Select object parent returns to the source for another projection. Selection navigation does not change the scene.

Import decal PNG texture opens a PNG file for subsequent bakes. The importer accepts grayscale and color images, including Adam7 interlaced images up to 1024 pixels per side and 8 MB. Decal textures are embedded in baked meshes. Failed imports leave the previous selection intact.

Import particle sprite PNG in Ctrl+P assigns an embedded image to the selected emitter, up to 256 by 256 pixels. Clear custom particle sprite restores the procedural choice. Toggle particle sprite also clears the custom image. Scene format 39 stores the image and older scenes retain their procedural sprites. The Windows preview uses the shared texture upload cache.

Scene format 40 stores each distinct particle sprite image once and references it from later emitters. Loaded emitters share the decoded pixels. Version 39 inline images remain supported. References must follow their image definition.

The particle inspector Color tab provides shape, Import and Clear buttons. Import opens the PNG picker. Clear restores the procedural sprite without changing other emitter settings.

The Windows editor can preview a selected water surface with Toggle selected water wave preview in Ctrl+P. The preview uses the scene wave field and a transient 24-segment grid. It stops on edits, undo, redo and Play. The scene retains its planar water identity and the preview settings are not saved. The default Windows water preview is translucent and does not cast a shadow.

The Windows play and exported-player renderer samples the play session's wave field and simulation time. Visible water instances share one transient local mesh per draw. Pausing freezes the waves and stepping advances them. The default surface is translucent and does not cast a shadow.

Select a dynamic box and use Toggle box buoyancy in Ctrl+P to enable water forces. Increase or Decrease box water density ratio changes the ratio by 0.25. Toggle box water drag switches between zero and 2 per second. These edits support undo and save with the scene.

Windows water defaults to 0.65 opacity in the rendering pass. Explicit object material overrides retain their own opacity. Water is sorted with other transparent objects and the default surface does not cast shadows. Object-center sorting can still produce artifacts at intersections. Refraction remains open.

Ctrl+P provides gentle, rough and flat water presets plus wave height and speed adjustments. These controls edit the shared scene field, support undo and redo, and affect both editor preview and play. PlaySession can still override its field without changing the scene.

Set scene camera from view captures the current world-space camera pose. View scene camera returns the editor view to that pose. Clear scene camera removes it with undo support. These commands are available in Ctrl+P.

During Play, toggle the play camera to cycle through first person, third person and the authored scene camera when available. The scene camera stays fixed in world space.

Edit scene camera X, Y, Z, yaw degrees and pitch degrees in Ctrl+P to adjust the fixed camera numerically. Edits validate and support undo.

The editor displays the authored camera as a wireframe frustum outside Play. The marker uses a 16:9 view for illustration.

Capture camera sequence key records the editor view at one-second intervals in a temporary sequence. Preview camera sequence midpoint samples the track. Cycle camera sequence interpolation selects linear, smooth or cubic. Clear camera sequence discards the temporary keys. The preview applies the sampled field of view and roll.

Save camera sequence and Load camera sequence in Ctrl+P use standalone .gana-camera files. Loading validates the entire file before replacing the current keys. These files are independent of the scene save.

Use Preview camera sequence at time to scrub in seconds. Edit last camera key time and Edit last camera key field of view change the final key after validation. The viewport applies the sampled field of view.

Toggle camera sequence playback in Ctrl+P to preview the track in the editor. Playback restores the previous view on completion or when toggled off. Play mode stops the preview. The preview applies the sampled field of view and roll.

PlaySession can start a cinematic timeline, pause or seek it, drain crossed markers and stop the camera override. It advances with fixed simulation steps and holds the final pose until stopped. The full runtime pose includes roll and field of view. The Windows viewport renders position, orientation and vertical field of view.

Add cinematic marker at preview time creates a named cue on the camera track. Edit last cinematic marker name or time and Remove last cinematic marker in Ctrl+P. Marker times must stay within the camera sequence. Loading or clearing a camera sequence clears its temporary markers.

Save cinematic timeline and Load cinematic timeline in Ctrl+P use .gana-cinematic files containing the camera keys and markers. Loading validates the whole file before replacing the editor track. Standalone camera loads clear markers.

Play cinematic timeline in Ctrl+P starts a play session using the authored track. Crossed markers appear in the status line. Stop cinematic camera returns to the player camera. Stop Play ends the session. The final cinematic pose holds until the camera is stopped.

On Windows, cargo run -p gana_editor -- --cinematic-smoke-test compares rendered viewport pixels at two cinematic times. It checks the OpenGL error state.

Edit last camera key roll degrees in Ctrl+P rotates the final key around its forward axis. Values from -180 to 180 degrees are accepted. The key position and forward direction remain unchanged.

Select camera key number in Ctrl+P uses a one-based index and moves the preview to that key. Edit selected camera key time, field of view or roll degrees, or remove the selected key. Time edits preserve key order and at least one key must remain.

Edit selected camera key X, Y, Z, yaw degrees or pitch degrees in Ctrl+P to adjust the selected pose. Yaw accepts -180 to 180 degrees and pitch accepts -90 to 90 degrees. Orientation edits preserve roll.

Cinematic playback emits markers at time zero on its first positive advance. Seeking emits no markers and suppresses the initial cue. Loop boundaries emit the end markers followed by the next loop's zero-time markers.

Scene cinematic data is stored globally and remains independent of temporary camera key editing until explicitly bound.

Bind cinematic timeline to scene copies the validated temporary track into the scene with undo support. Edit scene cinematic timeline loads the bound track into the temporary editor. Remove scene cinematic timeline removes the binding.

The Play scene cinematic graph action uses an execution input and output. The bound scene timeline supplies its camera track.

Cinematic marker selection is session-only. Marker edits use the selected index without reordering the temporary track. Encoding sorts events by time.

Cinematic duration can extend beyond the camera track. The camera holds its final pose until the timeline ends.

The cinematic marker graph event has an execution output. Each crossed marker invokes it once, including equal-time markers.

Named cinematic event nodes store the cue name hash. Set graph value can edit the numeric ID.

The editor keeps a temporary localization catalog. Binding copies its validated encoding into the scene with undo. UI translation keys are edited in the UI document history.

Localization entry editing uses a temporary locale, key, text and plural form. Changes reach the scene only after binding the catalog again.

Localized UI preview holds a catalog snapshot and rebuilds after UI edits. It never changes the authored UI text.

Add graph set selected locale creates a graph action from the current localization locale. The catalog must declare the locale.

The Windows viewport reuses world transforms across frames when scene poses and hierarchy remain unchanged. Renaming objects does not force a transform rebuild.

Viewport diagnostics include the latest transform cache result and the number of recomposed or rebuilt objects. A later frame may already show a cache hit after an edit.

Search Toggle adaptive viewport resolution in Ctrl+P to enable or disable the session-only preview. Toggle viewport diagnostics to see the internal target dimensions and GPU timings. The scene render scale remains the upper limit. GPU timestamp support is required for automatic adjustment.

Search Cycle adaptive resolution target FPS to switch the GPU budget between 60, 120 and 30 FPS. The target is session-only and resets the adaptive timing history when changed.

Character preview supports a session-only loop range. Seek to a time and choose In or Out, or press I or O. Clear or U restores full-take looping. The markers appear on the timeline. The range applies while looping is enabled and resets when switching takes.

In character preview, Home and End jump to the full take endpoints. The left and right bracket keys jump to the loop in and out markers, falling back to the take endpoints when no range is set. These commands pause playback.

Character preview displays skeletal event markers above the timeline. Add event or Insert opens a name field at the playhead. Enter commits and Esc cancels. Remove or Delete removes the first event at the playhead. Prev event and Next event, or J and K, seek to adjacent event times. Ctrl+Z and Ctrl+Y undo and redo event edits alongside joint edits. Export clip includes the edited events.

Save events and Load events in character preview write and read .gana-events files. Ctrl+Shift+S and Ctrl+Shift+O open the same dialogs. Loading validates the entire list against the selected clip duration before applying it as one undoable edit.

Rename or F2 edits the first event at the playhead. Enter commits the name and Esc cancels. Event time is preserved.

Prev/Next event select individual events, including events at the same time. The selected marker is highlighted. Seek to a new time and choose Move or press M to retime the selected event. Rename and Remove operate on the selected event at the playhead when times overlap.

Click the small event markers above the character timeline to select and seek to an event. Repeated clicks on a shared marker cycle through its events.

The Events button or V toggles the recent playback event monitor. It retains the latest 64 crossed events and displays the most recent six. Seeking or changing takes clears the log.

Select a bone in character preview, adjust its local rotation, and choose Key joint or press T. Gana creates a session take with the selected joint keyed at the playhead. Other pending joint offsets are baked into the new take. The source take remains unchanged. Export clip saves the skeletal result.

The Takes panel supports Up and Down to focus rows, Page Up and Page Down to move between pages, Enter to select, and Esc to dismiss without selecting.

## Disk-backed content browsing

Open disk-backed asset catalog in the File menu to select a catalog and its source folder. The Content browser pages records on demand. Selecting a source opens its existing Details controls. Search runs on a cancellable worker and retains matching record positions. Rebuild the catalog after source changes. Index all project models reads records in the background.

Tools > Export dependency snapshot saves the current registry for read-only
impact queries. Select a model or media source and use Inspect dependency
snapshot in Details to choose a snapshot. Export again after registry changes.
Snapshot export and inspection run in the background. The editor waits for an
active export to finish before closing.
Index focused project model runs on the background indexing worker.

Import heightmap in command search opens a preview for binary PGM, grayscale PNG and supported projected elevation GeoTIFF files. Set tile side, sample spacing and the height range, then import. The preview shows the tile grid and an estimate of base height and mesh data. The estimate excludes caches and GPU allocations. Tile generation runs in the background and installs as one undoable scene edit. Grayscale PNG heightmaps support up to 4097 samples per side and preserve 16-bit samples. Texture import retains its separate limits. The PNG source bound includes 1 MiB for container overhead.

Export World writes a new world directory with verified virtual texture
products from the open scene bundle or project content folder. Export fails
without publishing the destination if a required product is missing or invalid.
Streamed world preview virtual page rendering remains open.

Aligned terrain border normals update progressively while editing. The viewport
keeps the previous published border during a rebuild and replaces it when the
new result is ready. Mismatched heights require seam repair before shared
normals can be generated.
