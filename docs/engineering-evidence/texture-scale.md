# Texture scale

Decoded textures no longer enforce the former 1024-pixel side ceiling or the
8 MiB aggregate mesh texture budget. PNG, JPEG, BMP and TGA import paths accept
larger images. Scene mesh records, glTF and OBJ import and mip archives retain
their dimensions. Virtual texture source layouts can exceed 4096 pixels per
side while retaining bounded page sizes.

Checked dimension arithmetic, image structure validation, PNG inflation sized
to the declared scanlines and archive checksums remain in place. Tests cover
2049-pixel mip archives, large grayscale PNG decoding and virtual layouts.

GPU residency budgets and hardware texture dimensions still apply. Large
images and PNG tile generation currently materialize decoded source data.
Out-of-core decoding, GPU pressure tests and visual qualification remain open.
