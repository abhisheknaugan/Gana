# Terrain erosion

The heightfield API provides deterministic thermal erosion. Each iteration transfers material downhill when the slope exceeds the configured talus angle. Transfers are accumulated before applying them, so traversal order does not alter the result. Heights use double precision during the solve and are stored as single precision afterward.

The outer sample ring remains fixed. This preserves existing shared border heights, but prevents material exchange across tile boundaries. Cross-tile erosion and hydraulic erosion remain open work. Paint weights and material layers are retained.

Select a terrain and use **Erode slopes** in the terrain toolbar, or **Erode terrain slopes** in the command palette. The editor creates an instance-local terrain asset and supports undo and redo. Flat terrain produces no edit.

Core tests cover repeatability, mass conservation within float rounding, fixed borders, paint preservation and invalid settings. Editor tests cover instance isolation and undo and redo. Surveyed landscape comparison remains unverified.
