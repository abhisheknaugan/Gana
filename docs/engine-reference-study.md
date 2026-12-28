# Engine reference study

## Scope

This study uses publicly available engineering talks and documentation. It informs Gana's design and does not establish comparative performance. Decima is proprietary and public material exposes selected systems. Documentation changes over time. Recheck sources when implementing a design.

## Decima

Guerrilla describes work on streaming, memory allocators and asset conversion in its [Horizon streaming talk](https://www.guerrilla-games.com/read/Streaming-the-World-of-Horizon-Zero-Dawn). Its [visibility presentation](https://www.guerrilla-games.com/media/News/Files/GCAP2017_DecimaVisibility.pdf) and [SIGGRAPH rendering presentation](https://www.guerrilla-games.com/media/News/Files/DecimaSiggraph2017.pdf) provide additional rendering context. The [volumetric superstorms presentation](https://media.gdcvault.com/GDC%2B2022/Speaker%2BSlides/TheReal-timeVolumetricSuperstormsOfHorizonForbiddenWest_Schneider_Andrew.pdf) discusses the visual system.

Gana should evaluate visibility and residency together on moving camera routes, measure conversion costs and qualify atmosphere in motion. Do not infer undocumented implementation details or assume the same performance on different hardware.

## CRYENGINE

The [profiling documentation](https://www.cryengine.com/docs/static/engines/cryengine-5/categories/23756813/pages/28184591) separates main, render and GPU work. The [layer streaming guide](https://www.cryengine.com/docs/static/engines/cryengine-5/categories/23756816/pages/25534433) describes layer activation and recommends testing in game mode.

Gana should expose per-system traces and streaming diagnostics, and test the actual packaged player through load and unload transitions. Measure spikes and content pop rather than assuming that hiding a layer frees its resources.

## Unreal Engine

[World Partition](https://dev.epicgames.com/documentation/unreal-engine/world-partition-in-unreal-engine) documents cell streaming around sources. [Derived Data Cache](https://dev.epicgames.com/documentation/en-us/unreal-engine/using-derived-data-cache-in-unreal-engine) describes reusable derived products. [Cooking](https://dev.epicgames.com/documentation/en-us/unreal-engine/cooking-content-in-unreal-engine) and [virtual assets](https://dev.epicgames.com/documentation/en-us/unreal-engine/overview-of-virtual-assets-in-unreal-engine) cover platform products and bulk data. The [profiling guide](https://dev.epicgames.com/documentation/en-us/unreal-engine/introduction-to-performance-profiling-and-configuration-in-unreal-engine) explains frame costs and resource tradeoffs.

Gana should test spatial partitioning, dependency-aware incremental cooking and on-demand payloads. Unreal offers useful techniques with real costs and configuration choices. A blanket claim that it is unoptimized is unsupported. Compare a fixed workload and quality level before making performance judgments.

## Godot

The [large world coordinates guide](https://docs.godotengine.org/en/4.4/tutorials/physics/large_world_coordinates.html) describes precision and origin-shifting tradeoffs. The [3D optimization guide](https://docs.godotengine.org/en/stable/tutorials/performance/optimizing_3d_performance.html) covers visibility, levels of detail and rendering costs. [Import configuration](https://docs.godotengine.org/en/stable/tutorials/assets_pipeline/importing_3d_scenes/import_configuration.html) describes source scenes and editable import settings.

Gana should keep source data distinct from editable products, make reimport predictable, and measure coordinate precision and rendering costs across streamed boundaries.

## Unity

[Addressables](https://docs.unity.com/en-us/com.unity.addressables/4.1.2/manual) describes asset location, dependencies and runtime loading. Its [memory guidance](https://docs.unity.com/en-us/com.unity.addressables/4.1.2/manual/memory-assets) explains reference counts and residency behavior. [HDRP](https://docs.unity.com/en-us/engine/6000.6/manual/render-pipelines/high-definition-render-pipeline) describes physically based lighting and hardware requirements.

Gana should make resource ownership observable, detect repeated load and unload churn, and qualify visual quality and hardware requirements for each rendering tier.

## Applying the study

| Decision | Verification |
| --- | --- |
| Stream world and asset data in independently managed units | Traverse dense and sparse routes, reverse direction and record peak memory, IO and frame percentiles |
| Cache derived products by source, settings, dependencies and tool version | Change one input and verify the right products rebuild, then reproduce from a cold cache |
| Integrate editor and runtime from the first working path | Edit, save, reload and package the same scene with shared identities and visible diagnostics |
| Bound work per frame while preserving source content | Stress mixed rendering, simulation and IO; record queue delays and quality changes |
| Make visual quality a measured deliverable | Compare calibrated reference captures and moving sequences at documented settings |

These are proposed Gana decisions. The [goal register](engineering-goals.tsv) records qualification status. The [integration contracts](engineering-contracts.tsv) describe the cross-system connections to exercise during construction. No engine reference can guarantee that Gana has no undiscovered gaps.
