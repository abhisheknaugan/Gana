# Editor reference study

## Scope

This study covers public editor documentation for Unreal, Unity, Godot and CRYENGINE, public material about Decima, and selected community discussions. It describes workflows and placement patterns. Decima's internal editor layout is not publicly documented in enough detail to infer a complete menu tree. The study is a starting point for the [Gana placement plan](editor-placement-plan.md).

## Reference workflows

| Editor | How a person works | Placement lesson for Gana |
| --- | --- | --- |
| Unreal | The level viewport, Outliner, Details and Content Browser work together. Create places actors, asset editors open from the browser, and Play has multiplayer options. Landscape has a mode with sculpt and paint tools, each with brush and layer controls. | Keep common scene operations close to selection. Open specialized editors from assets. Put play configuration beside Play and keep project configuration separate. |
| Unity | The Hierarchy selects scene instances, the Project window selects assets, and the Inspector changes according to the target. Terrain exposes neighbor tiles, sculpt and paint, vegetation and settings. Animator controllers organize states and transitions. | Make instance and source ownership visible. Put terrain operations under a terrain context and animation state editing in an asset workspace. |
| Godot | Scene and FileSystem docks flank the viewport. The Inspector follows the selected node. Animation, audio and debugging use the bottom panel. Contextual toolbars change with the active workspace. Project and editor settings are separate. | Reserve a bottom region for wide timelines and output. Show context-sensitive controls without filling the permanent toolbar. |
| CRYENGINE | Sandbox provides an Asset Browser and Properties panel, with separate terrain, audio, material and sequence tools. Asset editors integrate with the asset system and can be reopened from the browser. | Use a shared asset-opening contract and discipline-specific editors. A tool should know which asset it edits and how to save it. |
| Decima | Public talks describe integrated world and animation workflows, including external animation authoring and engine preview. Public material does not establish the exact menus or panel hierarchy. | Learn from the content pipeline and iteration loop. Avoid inventing details about proprietary tools. |

## References

- [Unreal editor interface](https://dev.epicgames.com/documentation/unreal-engine/unreal-editor-interface)
- [Unreal Details panel](https://dev.epicgames.com/documentation/unreal-engine/details-panel?application_version=4.27)
- [Unreal project settings](https://dev.epicgames.com/documentation/unreal-engine/project-settings-in-unreal-engine)
- [Unreal landscape sculpt](https://dev.epicgames.com/documentation/unreal-engine/landscape-sculpt-mode-in-unreal-engine), [paint](https://dev.epicgames.com/documentation/en-us/unreal-engine/landscape-paint-mode-in-unreal-engine) and [brushes](https://dev.epicgames.com/documentation/unreal-engine/landscape-brushes-in-unreal-engine)
- [Unreal landscape technical guide](https://dev.epicgames.com/documentation/unreal-engine/landscape-technical-guide-in-unreal-engine)
- [Unreal multiplayer testing](https://dev.epicgames.com/documentation/unreal-engine/testing-multiplayer-in-unreal-engine) and [network emulation](https://dev.epicgames.com/documentation/en-us/unreal-engine/using-network-emulation-in-unreal-engine)
- [Unity interface](https://docs.unity3d.com/Manual/UsingTheEditor.html), [Inspector](https://docs.unity3d.com/Manual/UsingTheInspector.html), [terrain tools](https://docs.unity3d.com/Manual/TerrainTools.html) and [Animator Controller](https://docs.unity3d.com/Manual/class-AnimatorController.html)
- [Godot editor interface](https://docs.godotengine.org/en/stable/getting_started/introduction/first_look_at_the_editor.html), [animation editor workflow](https://docs.godotengine.org/en/stable/tutorials/animation/introduction.html) and [AnimationTree](https://docs.godotengine.org/en/stable/tutorials/animation/animation_tree.html)
- [CRYENGINE Sandbox](https://www.cryengine.com/features/view/sandbox), [editor tools](https://www.cryengine.com/docs/static/engines/cryengine-5/categories/23756816/pages/26872552) and [asset system](https://www.cryengine.com/docs/static/engines/cryengine-5/categories/23756813/pages/26873096)
- [Guerrilla player traversal mechanics presentation](https://www.guerrilla-games.com/media/News/Files/GDC2017_VanGrinsven_PlayerTraversalMechanics.pdf) and [Decima overview](https://www.guerrilla-games.com/decima)

## Community friction

These are individual reports, useful as hypotheses for testing. They do not establish how common a problem is.

| Report | Design response to test |
| --- | --- |
| [Unity multi-column project inspector discussion](https://discussions.unity.com/t/multi-column-project-inspector/1706209) | Keep source inspection stable while browsing. Plan pinned inspectors and a clear target label. |
| [Unity back-button discussion](https://discussions.unity.com/t/will-unity-editor-ever-have-a-back-button/1522767) | Preserve selection history and provide a way back from an opened asset. |
| [Unreal transform precision discussion](https://forums.unrealengine.com/t/how-can-i-make-small-very-detailed-movements-of-objects/320509) | Support exact numeric entry and fine adjustment. Test both pointer and keyboard workflows. |
| [Godot inspector expansion discussion](https://forum.godotengine.org/t/animate-inspector-sections-when-expanding-and-collapsing/143609) | Keep expanding sections stable and preserve the user's location. Evaluate motion with reduced-motion support. |
| [Godot animation resource discussion](https://forum.godotengine.org/t/how-to-use-animation-or-animationlibrary-resources-for-a-custom-data-class/126584) | Make animation ownership and reuse explicit. Show which skeleton and clip a track targets. |

## Decisions

- Keep the viewport central and use a compact hierarchy, contextual Details and a resizable bottom area.
- Use asset type to choose an editor. Single-click selects and inspects. Double-click opens a suitable editor when one exists.
- Place tools where the task happens. Terrain generation belongs in Terrain, replication inspection in Networking and multiplayer testing beside Play.
- Give advanced options expandable sections and search. Preserve the target and document ownership of each value.
- Keep the application theme neutral, readable and consistent. Use color for scene content, meaningful graph types and status.
- Validate with task tests before calling a layout complete. Public references suggest patterns and do not prove that a specific layout works for Gana.
