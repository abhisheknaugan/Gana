# V1 production review and scope freeze

## Decision

Keep the existing [V1 contract](v1-scope.md) and delivery sequence. Use this
review, the [earlier bottleneck audit](production-bottleneck-audit.md) and the
[readiness review](v1-readiness-review.md) together as production references.
The findings below refine evidence for existing requirements. They do not add
features to the release contract.

Fix defects that prevent the agreed acceptance gates from passing. Record new
evidence against the existing requirement and finding IDs. Defer new features,
competitive comparisons and further scope expansion until after V1. A newly
discovered release blocker still needs a fix or an explicit release decision.
No review can establish that a large engine has zero remaining defects.

## Review coverage

The baseline is commit `32054475`. The [file snapshot](production-review-snapshot.tsv)
records 615 tracked text files and 243,945 lines, including 394 engine Rust
files with 183,323 lines. It also includes documentation, tools, fixtures,
generated pages and vendored code. Binary files and files without UTF-8 text
are excluded. Fingerprints normalize Windows line endings and use a
noncryptographic hash for identification.

The Rust review tool scans text line by line for source markers and provides a
path and line number for each match. The engine summary counted 807 blocking
markers, 1,501 copy markers, 668 capacity markers, 1,130 unsafe markers,
9,642 panic or unwrap markers, 48 ignored markers, 52 platform markers and
37 unsupported markers. These are matching lines, including tests, comments
and strings. They are not counts of bugs.

The detailed review followed the scene, world, rendering, player, export,
networking and editor paths and checked relevant tests and documents. The
automated scan covers the text lines, but cannot establish the semantics of
every line. Vendored code was inventoried and scanned as upstream code.
An independent line-by-line security review of those dependencies remains
unverified.

The [risk baseline](production-risk-baseline.tsv) is checked in CI on pushes
and pull requests. New unfinished-code, unsafe, ignored-test, platform and
unsupported markers in engine Rust files require review. Counts are tracked
per file and category. A change that replaces a marker with another marker in
the same file can escape detection. The check cannot discover arbitrary
logic or performance defects. The named limit inventory remains a separate
check. Review the source and acceptance tests when either check reports a
change before updating its baseline.

## Release blockers and high risks

- **R01 · Rendering parity · V1-07, V1-08.** The [player](../crates/gana_player/src/window.rs) and [world preview](../crates/gana_player/src/world_window.rs) clear the background with the environment sky color. The [procedural sky shader](../crates/gana_editor/src/sky.rs) is in the editor. The runtime has [sky and weather math](../crates/gana_runtime/src/environment.rs), but these player paths do not invoke it. Compare matched editor and packaged captures with sun, clouds, fog and weather. The visual parity gate remains open.
- **R02 · Post processing parity · V1-07.** The [editor render path](../crates/gana_editor/src/render.rs) reads scene post-processing settings. The player window paths do not use the scene post-processing settings or the tone mapper. Verify exposure, tone mapping, bloom, antialiasing and render scale in packaged output against the editor.
- **R03 · Texture streaming integration · V1-07, V1-11.** [Mip streaming](../crates/gana_runtime/src/surface_mip_stream.rs) and [asynchronous sources](../crates/gana_runtime/src/texture_prefetch.rs) exist. The editor references found during this review are in its tone-map smoke test, and the player constructs the full [texture device](../crates/gana_runtime/src/gl_texture_device.rs). Exercise file-backed mips in an exported world with changing viewpoints and verify bounded uploads and recovery.
- **R04 · Texture lifetime · V1-11, V1-27.** Player windows use a fixed texture budget. The shared device evicts textures unused in the current frame and protects surface keys. An ordered usage index avoids sorting the full cache under pressure. Mock traversal covers disjoint areas and return travel. Player profiles report residency and pressure. Qualify repeated travel on target GPUs and assess visible working sets larger than the budget.
- **R05 · Memory accounting · V1-11, V1-27.** [World options](../crates/gana_runtime/src/world_runtime.rs) cover selected serialized and estimated cell bytes. The [terrain cache](../crates/gana_runtime/src/world_terrain_cache.rs) explicitly excludes caller scenes, meshes and GPU resources. Measure peak process and device memory including decode staging, shared assets, caches and render targets. A cell budget alone cannot certify the total.
- **R06 · Decode and cancellation peaks · V1-11.** [Cell loading](../crates/gana_runtime/src/world_store.rs) permits an in-progress file read or final validation to finish before cancellation. [Budget rejection](../crates/gana_runtime/src/world_runtime.rs) can occur after decoding. Test oversized valid cells and rapid cancellation with process memory and latency recording. Consider admission estimates and smaller independently loadable products within the existing streaming work.
- **R07 · Streamed gameplay boundaries · V1-11, V1-14, V1-16.** [Scene replacement](../crates/gana_runtime/src/session.rs) rejects unsupported stateful behavior and changing global documents. The [streamed start path](../crates/gana_player/src/world.rs) constructs a package with no behavior bundle. Test the agreed playable world with navigation, interactions, audio, effects and persistent state across unload and reload.
- **R08 · Packaging paths · V1-04, V1-28.** [Editor export](../crates/gana_editor/src/player_export.rs) copies a Windows player and writes a single encoded scene with optional sidecars. [Player package loading](../crates/gana_player/src/lib.rs) reads that scene under the inline byte limit. Verify a full partitioned showcase exported from normal authoring, with independently cooked assets, manifests, licenses and a clean machine launch.
- **R09 · Platform support · V1-07, V1-23.** The [player entry point](../crates/gana_player/src/main.rs) returns an explicit error for native graphics outside Windows. Headless tests on Linux and macOS do not establish desktop rendering support. Qualify actual native rendering and audio on the declared targets.
- **R10 · Dedicated server and trust boundary · V1-22, V1-28.** [Multiplayer server](../crates/gana_runtime/src/multiplayer_server.rs) is a library and requires the caller to authenticate identities and addresses. [Transport](../crates/gana_runtime/src/transport.rs) states session IDs do not authenticate peers. Deliver and test the headless server host, authentication integration and eight-client loss, latency and reconnect scenario. No security guarantee follows from UDP session IDs.
- **R11 · Reference hardware · V1-07, V1-11, V1-27.** The contract calls for 1080p at 60 FPS on the named Windows baseline and a 10 km world. Existing headless routes and small GPU smokes do not establish p95 or p99 interactive frame time, peak RAM or VRAM. Record cold and warm traversal with quality settings and hardware.
- **R12 · Content limits · V1-04, V1-05.** [Scene encoding](../crates/gana_core/src/scene_io.rs) embeds general meshes and enforces 32 MiB. [Model import](../crates/gana_assets/src/lib.rs) and [textures](../crates/gana_core/src/texture.rs) impose additional limits. Test valid large assets, shared references, migration and malformed inputs. Terrain bundles already support a path beyond the inline cap, as verified below.
- **R13 · World index scale · V1-11.** The [world catalog](../crates/gana_core/src/world_catalog.rs) uses a spatial index and bounds cells and references. Large overhanging content can consume reference capacity. Measure index construction and query cost for dense and sparse worlds with long objects.
- **R14 · Snapshot work · V1-11, V1-27.** [World preview](../crates/gana_player/src/world.rs) rebuilds a combined scene when residency changes. [Cell combination](../crates/gana_core/src/world_cells.rs) clones and validates collections. [HLOD snapshots](../crates/gana_player/src/world.rs) also clone scene data for work. Profile installation time and peak allocations during fast travel.
- **R15 · Frame preparation · V1-07, V1-09.** [Terrain preparation](../crates/gana_runtime/src/scene_terrain.rs) clones scene data for the frame and permits resident chunk rebuilds beyond the new-chunk allowance. Measure edits and traversal separately. A new-chunk count does not bound rebuild time.
- **R16 · Physics scaling · V1-12.** The [rigid box solver](../crates/gana_runtime/src/rigid_box.rs) clones its world for transactional steps and sorts bounds for broad phase. Dense overlapping intervals can produce many candidate pairs. Profile dense contacts and preserve rollback behavior while reducing work.
- **R17 · Physics feature coverage · V1-12.** The [scene adapter](../crates/gana_runtime/src/scene_rigid_boxes.rs) imports boxes and explicitly rejects unsupported settings. [Streaming dynamics](../crates/gana_runtime/src/dynamics.rs) rejects runtime constraint topology changes. Verify the required shapes, filters, queries and constraints across editor and player.
- **R18 · Lighting quality · V1-07.** The [uniform selection path](../crates/gana_runtime/src/local_light_selection.rs) selects four lights per type. [Clustered lighting](../crates/gana_runtime/src/gl_clustered_lights.rs) is a separate implementation. Verify which path the production player uses and test dense scenes on target hardware.
- **R19 · Shadow movement · V1-07.** [Player shadows](../crates/gana_player/src/shadows.rs) cache unchanged views and casters. Moving views invalidate the local map. Measure movement cost and distant coverage against the existing quality gate.
- **R20 · Visual scripting · V1-15.** [Graph compilation](../crates/gana_runtime/src/graph.rs) bounds graph size and execution work. [Entity graph documents](../crates/gana_runtime/src/scene_behavior_graph_document.rs) are separate from the editor scene graph binding. Verify reusable entity graphs, live debugging and packaged behavior.
- **R21 · Materials and animation · V1-06, V1-13.** The [material shader](../crates/gana_runtime/src/material_shader.rs) and [animation machine](../crates/gana_runtime/src/animation_machine.rs) provide runtime foundations. The [readiness review](v1-readiness-review.md) identifies missing visual material and animation authoring paths. Test shared instances and a retargeted locomotion character end to end.
- **R22 · Cinematics and audio · V1-17, V1-20.** The [timeline](../crates/gana_runtime/src/timeline.rs) models camera cuts and events. Full audio and animation tracks need qualification against the contract. [Windows audio output](../crates/gana_win32/src/audio_output.rs) does not establish other target device recovery. Test long audio, mixing and interruption.
- **R23 · Import fidelity · V1-05.** [Character import](../crates/gana_assets/src/character.rs) rejects required extensions, static morph weights and more than four skin influences. [Model import](../crates/gana_assets/src/lib.rs) has different supported paths. Build a documented corpus of accepted, converted and rejected variants, including compressed audio and HDR environments.
- **R24 · Project recovery · V1-01, V1-02, V1-29.** [Project settings](../crates/gana_editor/src/editor_chrome.rs) use direct file writes and silently ignore read errors. [Dock loading](../crates/gana_editor/src/dock.rs) falls back to a default layout. Test interrupted writes, corrupt settings, portable paths, keyboard focus and DPI restoration.
- **R25 · Game UI and input · V1-19, V1-26.** [UI storage](../crates/gana_runtime/src/ui_io.rs) and [input mapping](../crates/gana_runtime/src/input.rs) have bounded models. Native composition, controller remapping and localized packaged settings still need end-to-end evidence. Test multiple scripts, focus order and resolutions.
- **R26 · Packaging verification · V1-28.** The [export smoke harness](../crates/gana_editor/src/player_export.rs) waits for the child to exit before draining its piped output. A sufficiently verbose child can fill a pipe and hit the timeout. Test large output and failure cleanup as well as clean installation and reproducible cooking.
- **R27 · Diagnostics and evidence · V1-27, V1-24, V1-25.** [Diagnostics](../crates/gana_runtime/src/diagnostics.rs) and [viewport profiling](../crates/gana_editor/src/viewport_profile.rs) cover parts of the pipeline. Collect correlated CPU, GPU, streaming, allocation and crash evidence on the same reference run. Verify clean builds and independent team edits.
- **R28 · Player budgets · V1-11, V1-27.** The [player world configuration](../crates/gana_player/src/world.rs) fixes distances, cell counts and byte allowances in code. The runtime exposes options. Verify project level profiles and overrides so developers can choose hardware targets and receive clear pressure reports.
- **R29 · Global lights · V1-07, V1-11.** [World splitting](../crates/gana_core/src/world_cells.rs) keeps point and spot lights in the global scene. Cells containing them are rejected during installation. Test a large world with local light ownership, visibility, streaming and stable references.
- **R30 · Repeated asset payloads · V1-04, V1-11.** [World splitting](../crates/gana_core/src/world_cells.rs) assigns referenced meshes and audio to each owning cell. [World export](../crates/gana_runtime/src/world_store.rs) writes those scenes independently. Measure disk growth and decode work when many cells share the same asset. Verify shared cooked products and deduplication.
- **R31 · Export interruption · V1-28, V1-01.** [World export](../crates/gana_runtime/src/world_store.rs) writes the catalog last and leaves an incomplete directory on failure. Verify a clear recovery and retry workflow after a failed write, including insufficient disk space. Existing output directories are protected from overwrite.
- **R32 · Loader throughput · V1-11.** [WorldLoader](../crates/gana_runtime/src/world_loader.rs) uses one worker even when multiple requests are in flight. Measure queue delay and cold traversal under slow IO and heavy decoding before changing concurrency. Cancellation may leave one blocking operation running.
- **R33 · Numeric conversion review · V1-05, V1-07, V1-12, V1-27.** An additional Clippy run enabled truncation and sign-loss warnings. It emitted 875 warning lines across the selected workspace targets, including repeated compilation contexts. Many conversions have prior bounds, such as the [glTF integer reader](../crates/gana_assets/src/lib.rs). Review conversions at file, GPU and network boundaries with adversarial values. The warning count is not a defect count.
- **R34 · Editor responsiveness · V1-04, V1-25.** The [editor guide](editor-design.md) documents focused indexing on the editor thread and batch indexing in the background. Measure large single imports and dependency scans while interacting with the editor. Verify cancellation and recovery when a source changes during import.
- **R35 · Qualification coverage · V1-27, V1-28.** The default test suite excludes ignored stress tests, benchmarks and interactive graphics tests. Run the relevant ignored checks explicitly on their required targets and retain their results. A default test pass alone leaves these paths unqualified.

## Measurements and checks

On Windows with a Ryzen 9 7900X, 32 GB installed class RAM and an RTX 4070
available, the following focused checks passed. These results do not qualify
the specified RTX 3060 class baseline. The benchmarks used CPU paths and did
not measure GPU frame time.

- The ignored terrain bundle stress test passed with a 35,655,594 byte bundle. The streamed world cell stress test also passed. These tests exercise terrain bundles, not arbitrary external mesh assets.
- The release rigid distance limit benchmark used 64 bodies for 120 ticks. Zero, four and sixteen solver passes took 1.85, 3.77 and 6.87 ms respectively in one run. The constrained cases recorded maximum final errors of 0.0126 and 0.0000215. This sparse synthetic case does not measure dense contact scaling.
- The release distant HLOD benchmark reported warm medians of 1.53 ms resident-only and 3.07 ms with 32 distant proxies. It includes 1 ms polling and is not a rendered frame measurement.
- An additional Clippy run with numeric conversion warnings completed successfully and produced 875 warning lines. The warnings need individual triage before any conversion is classified as a defect.

The [V1 readiness review](v1-readiness-review.md) and
[release catalog](v1-release.json) retain the other acceptance checks.
No runtime implementation or release gate was marked verified by this review.

## Continuing checks

Compile `tools/production_review.rs` with Rust from the repository root.
The tool accepts `scan` with an optional path prefix, `summary`, `check`,
`baseline` and `snapshot`. The CI workflow shows the build command.
The snapshot is an archival record of the baseline, not a live completeness
claim. The baseline command overwrites the risk counts and requires review.
Use the check after local changes and let CI repeat it on every push and pull
request. New defects found through tests or reports should be attached to the
existing V1 acceptance requirement.
