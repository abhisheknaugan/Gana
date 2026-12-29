# Gana

Gana is an open-source game engine built in Rust for realistic open-world games.

![Gana](docs/assets/gana.gif)

## Status

<p>
  <a href="https://abhisheknaugan.github.io/Gana/engineering.html"><img src="docs/engineering-status.svg" alt="Engineering goals qualified"></a><br>
  <a href="docs/engineering-reform.md">Engineering direction</a> · <a href="docs/engineering-goals.tsv">Goal register</a> · <a href="docs/engineering-contracts.tsv">Integration contracts</a> · <a href="https://abhisheknaugan.github.io/Gana/engineering.html">Live dashboard</a>
</p>

<details>
<summary>Historical V1 tracking</summary>

<p>
  <a href="https://abhisheknaugan.github.io/Gana/progress.html"><img src="docs/v1-status.svg" alt="Historical V1 release gates"></a><br>
  <a href="docs/v1-scope.md">V1 scope</a> · <a href="docs/roadmap.md">Previous roadmap</a> · <a href="docs/v1-readiness-review.md">Readiness review</a>
</p>

</details>

For the Windows editor workspaces and controls, see the [editor guide](docs/guide.md) and [editor UX architecture](docs/editor-ux-architecture.md).

Generate the optional alpine landscape showcase using the [reference world guide](docs/reference-world.md#alpine-showcase).

Scene environment lighting includes editable height fog. See [editor design](docs/editor-design.md) for its controls and current runtime coverage.

The Windows player uses distance-cascaded directional shadows with independent tile refresh. See the [shadow evidence](docs/engineering-evidence/runtime-shadow-cascades.md) for coverage and measured costs.

The [scene reflection probe](docs/engineering-evidence/local-reflection-probes.md) can be configured in Environment Details and captured by the Windows player. Editor viewport preview remains in development.

The Windows player uses simulation time for water waves and opaque scene capture for refraction, shallow-water shading and screen-space reflections. See the [water rendering evidence](docs/engineering-evidence/sky-water-rendering.md).
The Windows editor shares the water reflection trace and previews depth shading in its viewport.

Weather timelines drive cloud cover, visibility and surface wetness in the Windows player. See the [editor design guide](docs/editor-design.md) for authoring controls.
For runtime persistence, see [local save games](docs/save-games.md).
Authored box collision filters work in rigid previews, play sessions and prefabs. Their
current limits are documented in the [architecture](docs/architecture.md).
For game export, streamed-world gameplay, GPU payload diagnostics and frame profiling, see the [player guide](docs/standalone-player.md).
The player guide also covers loading world layers, preserving them in quick saves and testing them with headless scripts.
For the reproducible 10 km streaming fixture and shared mesh pages, see the [reference world guide](docs/reference-world.md).
The editor and player stream virtual textures, budget combined visible UV patches and update affected page-table regions. For compilation and usage, see the [asset import guide](docs/asset-import.md).

## Why Gana?

Gana is being built for creators who want to build beautiful, massive worlds with approachable tools. The goal is to bring realistic graphics, scalable performance and visual game development together in one open-source engine.

## What makes it special?

**Open-world focus** - terrain and scene tools are designed around realistic environments.<br>
**Performance first** - instancing, caching and visibility culling reduce rendering overhead in the Windows preview.<br>
**Visual editing** - sculpt terrain, paint texture layers, adjust lighting and edit scenes with undo.<br>
**Rust foundation** - memory safety and low-level control for engine development.<br>
**Open source** - explore the engine, contribute tools and shape its direction.

## Performance

A local synthetic Windows preview of 1,024 repeated meshes measured 0.84-0.88 ms with instancing versus 3.40-3.53 ms individually, with shadows disabled on NVIDIA OpenGL 4.6. Results vary by scene and hardware. [Benchmark details](docs/architecture.md#instanced-preview)

## Where we're headed

We are integrating rendering, world streaming, animation, physics and visual scripting into complete game creation workflows. Project status and planned work are tracked in the [roadmap](docs/roadmap.md), with [getting started and documentation](https://abhisheknaugan.github.io/Gana/guide.html).
