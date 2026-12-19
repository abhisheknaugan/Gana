# Development roadmap

This roadmap tracks the intended scope. A feature is complete when its behavior is implemented, tested and documented.

## 1. Editor foundation

- Native window and 3D viewport
- Editor camera, grid and coordinate axes
- Scene objects, selection and transform controls
- Hierarchy and property inspector
- Scene saving and loading
- Undo and redo

## 2. Assets and rendering

- Model and texture import, including glTF and GLB
- Asset browser and dependency tracking
- Materials, lights and shadows
- Physically based rendering and scalable quality settings
- Profiling and performance tests

## 3. World building

- Terrain sculpting and painting
- Vegetation placement and instancing
- Sky, atmosphere, water and weather
- World partitioning, background loading and level of detail
- Optional volumetric terrain

## 4. Gameplay tools

- Play and stop mode, input mapping and cameras
- Physics, collision and character movement
- Visual scripting with debugging and reusable graphs
- Animation, audio, UI and visual effects
- Navigation and AI behavior tools

## 5. Distribution

- Save games and persistent world changes
- Standalone game packaging
- Multiplayer and dedicated server support
- Platform testing, documentation and releases

## Reusing open-source components

Jolt Physics, Terrain3D, Effekseer, Godot Voxel and Recast Navigation are candidates for evaluation. Some are native libraries and others depend on Godot. Review their licenses and dependencies before integrating or porting code. Preserve required notices and record upstream versions.
