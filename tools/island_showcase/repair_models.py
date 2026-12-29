"""Repair showcase vegetation and replace open scan shells with closed rock meshes.

Run in Blender after prepare.py. The input models and downloaded maps stay unchanged.
"""
import bpy
import bmesh
import math
import random
import shutil
import sys
from pathlib import Path
from mathutils import Vector, noise

models, source, output = map(Path, sys.argv[sys.argv.index("--") + 1:])
output.mkdir(parents=True, exist_ok=False)

def join_meshes():
    meshes = [o for o in bpy.context.scene.objects if o.type == "MESH"]
    bpy.ops.object.select_all(action="DESELECT")
    for obj in meshes:
        obj.select_set(True)
    bpy.context.view_layer.objects.active = meshes[0]
    bpy.ops.object.join()
    obj = bpy.context.object
    obj.data = obj.data.copy()
    bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
    return obj

def export(name):
    bpy.ops.export_scene.gltf(filepath=str(output / (name + ".glb")),
        export_format="GLB", export_animations=False, export_cameras=False,
        export_lights=False, export_apply=True)

def leaf_material(name, color):
    mat = bpy.data.materials.new(name)
    mat.diffuse_color = (*color, 1)
    mat.use_nodes = True
    shader = mat.node_tree.nodes.get("Principled BSDF")
    shader.inputs["Base Color"].default_value = (*color, 1)
    shader.inputs["Roughness"].default_value = 0.76
    return mat

for index, name in enumerate(("island_tree_01", "island_tree_02", "island_tree_03")):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=str(models / (name + ".glb")))
    obj = join_meshes()
    rng = random.Random(734 + index)
    leaf_slots = {i for i, mat in enumerate(obj.data.materials)
                  if mat and "leaves" in mat.name.lower()}
    if not leaf_slots:
        raise RuntimeError("Missing source leaf material: " + name)
    centers = [p.center.copy() for p in obj.data.polygons if p.material_index in leaf_slots]
    if not centers:
        raise RuntimeError("Missing leaf faces: " + name)
    bm = bmesh.new()
    bm.from_mesh(obj.data)
    bmesh.ops.delete(bm, geom=[f for f in bm.faces if f.material_index in leaf_slots], context="FACES")
    bm.to_mesh(obj.data)
    bm.free()
    obj.data.update()
    mats = [leaf_material("Foliage " + str(i), c) for i,c in enumerate(
        ((0.035,0.13,0.024),(0.065,0.20,0.035),(0.11,0.25,0.045),(0.18,0.29,0.07)))]
    vertices, faces, slots = [], [], []
    for center in rng.sample(centers, min(2400, len(centers))):
        for _ in range(3):
            a = rng.random() * math.tau
            direction = Vector((math.cos(a), math.sin(a), rng.uniform(-0.45, 0.65))).normalized()
            side = direction.cross(Vector((0,0,1))).normalized()
            length = rng.uniform(0.17, 0.32)
            width = length * rng.uniform(0.28, 0.43)
            base = center + Vector(tuple(rng.uniform(-0.18,0.18) for _ in range(3)))
            mid = base + direction * length * 0.52
            k = len(vertices)
            vertices.extend((base, mid + side * width, base + direction * length,
                mid - side * width, mid + Vector((0,0,length * 0.09))))
            faces.extend(((k,k+1,k+4),(k+1,k+2,k+4),(k+2,k+3,k+4),(k+3,k,k+4)))
            slots.extend([rng.randrange(len(mats))] * 4)
    mesh = bpy.data.meshes.new("Leaf geometry")
    mesh.from_pydata(vertices, [], faces)
    mesh.update()
    leaves = bpy.data.objects.new("Leaves", mesh)
    bpy.context.collection.objects.link(leaves)
    for mat in mats:
        mesh.materials.append(mat)
    for p, slot in zip(mesh.polygons, slots):
        p.material_index = slot
    bpy.ops.object.select_all(action="DESELECT")
    obj.select_set(True)
    leaves.select_set(True)
    bpy.context.view_layer.objects.active = obj
    bpy.ops.object.join()
    export(name)
    print("REPAIRED", name, flush=True)

for index, (name, extent, count) in enumerate((
    ("boulder_01", 2.5, 1), ("coast_rocks_01", 9., 4), ("sand_rocks_small_01", 4., 3))):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    rng = random.Random(100 + index)
    mat = bpy.data.materials.new("Weathered basalt")
    mat.use_nodes = True
    nodes, links = mat.node_tree.nodes, mat.node_tree.links
    shader = nodes.get("Principled BSDF")
    folder = source / "textures" / "rock_boulder_dry"
    for channel, socket in (("Diffuse","Base Color"), ("Rough","Roughness"), ("nor_gl","Normal")):
        tex = nodes.new("ShaderNodeTexImage")
        tex.image = bpy.data.images.load(str(folder / (channel + ".png")), check_existing=True)
        if channel != "Diffuse":
            tex.image.colorspace_settings.name = "Non-Color"
        if channel == "nor_gl":
            normal = nodes.new("ShaderNodeNormalMap")
            links.new(tex.outputs["Color"], normal.inputs["Color"])
            links.new(normal.outputs["Normal"], shader.inputs[socket])
        else:
            links.new(tex.outputs["Color"], shader.inputs[socket])
    pieces = []
    for j in range(count):
        bpy.ops.mesh.primitive_ico_sphere_add(subdivisions=4, radius=1)
        obj = bpy.context.object
        radius = extent * (0.47 if count == 1 else rng.uniform(0.19,0.30))
        offset = Vector((rng.uniform(-8,8), rng.uniform(-8,8), rng.uniform(-8,8)))
        for v in obj.data.vertices:
            p = v.co.copy()
            n = noise.fractal(p * 2.3 + offset, 1., 2., 4)
            p *= 1. + 0.21 * n
            p.x *= radius * rng.uniform(0.99,1.01) * 1.25
            p.y *= radius * 0.92
            p.z = max(-0.68, p.z) * radius * 1.45 + radius * 0.99
            v.co = p
        if count > 1:
            a = math.tau * j / count
            obj.location = (math.cos(a)*extent*0.20, math.sin(a)*extent*0.20, -radius*0.14)
        bm = bmesh.new()
        bm.from_mesh(obj.data)
        if any(not edge.is_manifold for edge in bm.edges):
            raise RuntimeError("Rock must be closed")
        bm.free()
        obj.data.materials.append(mat)
        for p in obj.data.polygons:
            p.use_smooth = True
        pieces.append(obj)
    bpy.ops.object.select_all(action="DESELECT")
    for obj in pieces:
        obj.select_set(True)
    bpy.context.view_layer.objects.active = pieces[0]
    bpy.ops.object.join()
    bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
    export(name)
    print("CLOSED ROCK", name, flush=True)

for name in ("fern_02", "dead_tree_trunk"):
    shutil.copy2(models / (name + ".glb"), output / (name + ".glb"))

# Opaque curved blades retain their silhouette without alpha cutout loss.
bpy.ops.wm.read_factory_settings(use_empty=True)
rng = random.Random(731)
verts, faces, indices = [], [], []
mats = [leaf_material("Grass " + str(i), c) for i,c in enumerate(
    ((0.055,0.15,0.025),(0.10,0.23,0.035),(0.18,0.27,0.06)))]
for i in range(72):
    angle = rng.random() * math.tau
    radial = Vector((math.cos(angle), math.sin(angle), 0))
    side = Vector((-radial.y, radial.x, 0))
    base = radial * rng.uniform(0, 0.13)
    height = rng.uniform(0.24, 0.65)
    width = rng.uniform(0.012, 0.025)
    bend = radial * rng.uniform(0.10, 0.30)
    mid = base + bend * 0.3 + Vector((0,0,height*0.55))
    tip = base + bend + Vector((0,0,height))
    k = len(verts)
    verts.extend((base-side*width, base+side*width, mid-side*width*0.7,
                  mid+side*width*0.7, tip))
    faces.extend(((k,k+1,k+2),(k+1,k+3,k+2),(k+2,k+3,k+4)))
    indices.extend([rng.randrange(3)] * 3)
mesh = bpy.data.meshes.new("Grass blades")
mesh.from_pydata(verts, [], faces)
mesh.update()
obj = bpy.data.objects.new("Grass tuft", mesh)
bpy.context.collection.objects.link(obj)
for mat in mats: mesh.materials.append(mat)
for face, slot in zip(mesh.polygons, indices): face.material_index = slot
export("grass_medium_01")
print("GRASS geometry", flush=True)