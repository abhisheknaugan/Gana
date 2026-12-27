# Gana

Gana is an open-source game engine built in Rust for realistic open-world games.

![Gana](docs/assets/gana.gif)

## Status

The [version-one scope](docs/v1-scope.md) defines the release target, supported workflows and acceptance gates. The [roadmap](docs/roadmap.md) and dashboard track implementation evidence.

The [release gate catalog](docs/v1-release.json) tracks V1 acceptance separately from the existing subsystem checklist. See the [tracking workflow](docs/progress-workflows.md).

The [readiness review](docs/v1-readiness-review.md) records current integration blockers and verification work.

[![Gana progress](docs/status-badges.svg)](https://abhisheknaugan.github.io/Gana/progress.html)

[![Gana feature status map](docs/status-map.svg)](https://abhisheknaugan.github.io/Gana/progress.html)

For the Windows editor workspaces and controls, see the [editor guide](docs/guide.md) and [editor UX architecture](docs/editor-ux-architecture.md).
For runtime persistence, see [local save games](docs/save-games.md).
Authored box collision filters work in rigid previews, play sessions and prefabs. Their
current limits are documented in the [architecture](docs/architecture.md).
For game export, standalone execution and streamed-world gameplay, see the [player guide](docs/standalone-player.md).
The player guide also covers loading world layers, preserving them in quick saves and testing them with headless scripts.
For the reproducible 10 km streaming fixture, see the [reference world guide](docs/reference-world.md).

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
