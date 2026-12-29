# Terrain erosion

The heightfield API provides deterministic thermal erosion. Each iteration transfers material downhill when the slope exceeds the configured talus angle. Transfers are accumulated before applying them, so traversal order does not alter the result. Heights use double precision during the solve and are stored as single precision afterward.

The single-field operation fixes its outer sample ring. The connected-tile operation instead solves shared samples once and transfers material across internal tile edges. Only the exterior ring, including holes, remains fixed. Existing shared heights must match before starting. Paint weights and material layers are retained.

Select a terrain and use **Erode slopes** in the terrain toolbar, or **Erode terrain slopes** in the command palette. The editor creates an instance-local terrain asset and supports undo and redo. Flat terrain produces no edit.

Use **Erode tiles** to process the selected tile and its connected, aligned neighbors. Overlapping interiors are rejected. The editor stages the work in a background job, offers **Cancel terrain erosion** in command search, and rejects results if the scene changed during processing. A successful result is one undo step. Cancellation is checked between processing stages and iterations, and cannot interrupt mesh installation already in progress.

Core tests cover repeatability, mass conservation within float rounding, fixed borders, paint preservation, invalid settings, connected tile parity, seam rejection, cancellation and scene reload. Editor tests cover instance isolation, stale results and undo and redo.

The ignored `benchmark_tiled_thermal_erosion` test measured 43.53 ms median over five release runs on a Ryzen 9 7900X with Rust 1.100.1. It uses 16 tiles, 257 by 257 unique samples and 24 iterations. Timing includes scene installation and excludes initial scene cloning. The solver allocates a sparse sample index and neighbor table for the selected region. Very large regions require proportionally more memory. Hydraulic erosion and surveyed landscape comparison remain open.
