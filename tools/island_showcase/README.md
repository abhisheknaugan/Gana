# Hanalei Bay showcase

The sourced variant uses a 2 km square of USGS 3DEP bare-earth elevation near Hanalei Bay, Kauai. Coordinates are UTM zone 4N, EPSG:32604. The bounds are 446420,2454050 to 448420,2456050. The download is a 257 by 257 float GeoTIFF. The Rust reader accepts uncompressed, LZW-compressed and Deflate-compressed single-band elevation TIFFs. The source is described in [USGS 3DEP products](https://www.usgs.gov/3d-elevation-program/about-3dep-products-services).

The terrain is real elevation data. Vegetation, rocks, water and lighting are authored separately in Gana. Poly Haven assets are [CC0](https://polyhaven.com/license). The grass surface uses [ambientCG Grass 001](https://ambientcg.com/view?id=Grass001), also CC0. Blender preparation includes mesh simplification and vegetation and rock repairs. The original downloads remain unchanged.

From the repository root, choose new output paths and run the following. Blender must be on the path.

~~~powershell
./tools/island_showcase/download.ps1 C:/workspace/Gana-Island-Source
./tools/island_showcase/download_dem.ps1 C:/workspace/hanalei-bay.tif
./tools/island_showcase/download_grass.ps1 C:/workspace/Gana-Island-Source
blender -b -P tools/island_showcase/prepare.py -- C:/workspace/Gana-Island-Source C:/workspace/Gana-Island-Models
blender -b -P tools/island_showcase/repair_models.py -- C:/workspace/Gana-Island-Models C:/workspace/Gana-Island-Source C:/workspace/Gana-Island-Models-Final
cargo run --release --manifest-path tools/island_showcase/Cargo.toml -- C:/workspace/Gana-Hanalei-new C:/workspace/Gana-Island-Source C:/workspace/Gana-Island-Models-Final 42 C:/workspace/hanalei-bay.tif
gana_player --world C:/workspace/Gana-Hanalei-new --world-play
gana_walk_verify C:/workspace/Gana-Hanalei-new 25
~~~

The download is a live USGS export and can change as the source dataset is updated. The scene bundle is written beside the streamed world with the .editor extension. The walk verifier checks an out-and-back route along world X. It does not establish that every location is walkable or that water supports swimming.
