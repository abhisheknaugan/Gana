# glTF texture transforms

Gana imports `KHR_texture_transform` offsets, scales, rotations and UV set
overrides by baking the selected mapping into mesh UVs. The transform follows
the [Khronos extension specification](https://github.com/KhronosGroup/glTF/tree/main/extensions/2.0/Khronos/KHR_texture_transform).
The static, sectioned and character mesh paths share the importer. Required
instances of this extension are accepted. Other required extensions remain
rejected.

The mesh stores one UV mapping per primitive. All texture roles in a material
must therefore share the same selected set and transform. Conflicting mappings
produce an import error and a compatibility notice. Texture wrapping remains
restricted to repeat, and other glTF material limitations still apply.

Tests import a textured quad with a UV set override, nonuniform scale, rotation
and offset, compare the resulting coordinates, and reject conflicting or invalid
transforms. This is partial evidence for A04. Round-trip interchange and
independent per-texture mappings remain open.
