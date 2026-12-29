"""Prepare compact, grounded GLB copies with Blender. Original downloads remain intact."""
import bpy
import sys
from pathlib import Path
from mathutils import Vector

source, destination = map(Path, sys.argv[sys.argv.index("--") + 1:])
destination.mkdir(parents=True, exist_ok=False)
# Height for upright plants and rocks, horizontal extent for shoreline pieces.
specs = {
    "island_tree_01": (9.0, "height", 18000),
    "island_tree_02": (7.0, "height", 16000),
    "island_tree_03": (5.0, "height", 14000),
    "fern_02": (0.8, "height", 3500),
    "coast_rocks_01": (9.0, "width", 8000),
    "sand_rocks_small_01": (4.0, "width", 6000),
    "dead_tree_trunk": (6.0, "width", 5000),
    "boulder_01": (2.5, "height", 6000),
    "grass_medium_01": (0.65, "height", 1800),
}
for name, (size, axis, target) in specs.items():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=str(source / name / (name + "_1k.gltf")))
    meshes = [obj for obj in bpy.context.scene.objects if obj.type == "MESH"]
    if not meshes:
        raise RuntimeError("No meshes in " + name)
    bpy.ops.object.select_all(action="DESELECT")
    for obj in meshes:
        obj.select_set(True)
    bpy.context.view_layer.objects.active = meshes[0]
    bpy.ops.object.join()
    obj = bpy.context.object
    obj.data = obj.data.copy()
    bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
    triangles = sum(len(p.vertices) - 2 for p in obj.data.polygons)
    if triangles > target:
        modifier = obj.modifiers.new("Showcase reduction", "DECIMATE")
        modifier.ratio = target / triangles
        bpy.ops.object.modifier_apply(modifier=modifier.name)
    low = Vector(tuple(min(v.co[i] for v in obj.data.vertices) for i in range(3)))
    high = Vector(tuple(max(v.co[i] for v in obj.data.vertices) for i in range(3)))
    origin = Vector(((low.x + high.x) / 2, (low.y + high.y) / 2, low.z))
    extent = high.z - low.z if axis == "height" else max(high.x - low.x, high.y - low.y)
    for vertex in obj.data.vertices:
        vertex.co = (vertex.co - origin) * (size / max(extent, 0.001))
    for image in bpy.data.images:
        if image.source == "FILE" and max(image.size) > 512:
            factor = 512 / max(image.size)
            image.scale(max(1, round(image.size[0] * factor)), max(1, round(image.size[1] * factor)))
            image.pack()
    bpy.ops.export_scene.gltf(filepath=str(destination / (name + ".glb")),
        export_format="GLB", export_animations=False, export_cameras=False,
        export_lights=False, export_apply=True)
    print("Prepared", name, flush=True)
