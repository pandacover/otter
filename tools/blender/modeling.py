"""Object-mode cage editing. Stage topology on a detached BMesh and commit once."""
from array import array
from collections import defaultdict
import hashlib
import math

import bmesh
import bpy
from mathutils import Vector
from mathutils.bvhtree import BVHTree
from mathutils.geometry import intersect_point_line
from mathutils.kdtree import KDTree


def number(value, low, high):
    if type(value) not in (float, int) or not low <= value <= high:
        raise ValueError(f"Choose a number between {low} and {high}.")
    return value


def vector(value):
    if not isinstance(value, list) or len(value) != 3:
        raise ValueError("Expected local XYZ coordinates.")
    return Vector(number(n, -100000, 100000) for n in value)


def groups(obj):
    # Exclude masks, simulation groups and non-deforming control bones on rigs.
    rig = obj.find_armature()
    if rig:
        names = {bone.name for bone in rig.data.bones if bone.use_deform}
        return [g for g in obj.vertex_groups if g.name in names]
    return list(obj.vertex_groups)


def fingerprint(obj):
    if obj.type != "MESH" or obj.mode != "OBJECT":
        raise ValueError("Choose a mesh in Object Mode.")
    mesh = obj.data
    if (len(mesh.vertices) > 150000 or len(mesh.edges) > 400000
            or len(mesh.loops) > 600000 or len(obj.vertex_groups) > 1024):
        raise ValueError("Use Blender to edit this high-density mesh.")
    # The object's pose stamp cannot identify a moved vertex or a rewired edge.
    # Use native array copies for geometry and include sparse weights on rigs.
    digest = hashlib.sha256()
    digest.update(repr((mesh.session_uid, mesh.has_custom_normals,
                        [(g.name, g.lock_weight) for g in obj.vertex_groups],
                        [g.index for g in groups(obj)])).encode())
    for collection, key, code, width in ((mesh.vertices, "co", "f", 3),
                                         (mesh.edges, "vertices", "i", 2),
                                         (mesh.loops, "vertex_index", "i", 1),
                                         (mesh.polygons, "loop_start", "i", 1)):
        values = array(code, [0]) * (width * len(collection))
        collection.foreach_get(key, values)
        digest.update(len(values).to_bytes(4, "little"))
        digest.update(values)
    if obj.vertex_groups:
        for vertex in mesh.vertices:
            if vertex.groups:
                digest.update(repr((vertex.index, [(g.group, g.weight) for g in vertex.groups])).encode())
    return digest.hexdigest()


def selection(bm, kind, index, point=None):
    elements = {"vertex": bm.verts, "edge": bm.edges, "face": bm.faces}.get(kind)
    if elements is None or not elements:
        raise ValueError("Choose an available vertex, edge or face.")
    elements.ensure_lookup_table()
    if point is not None:
        p = vector(point)
        if kind == "vertex":
            return min(elements, key=lambda v: (v.co - p).length_squared)
        if kind == "face":
            index = BVHTree.FromBMesh(bm).find_nearest(p)[2]
        else:
            def distance(edge):
                a, b = (v.co for v in edge.verts)
                if a == b:
                    return (a - p).length_squared
                q, t = intersect_point_line(p, a, b)
                return ((a if t < 0 else b if t > 1 else q) - p).length_squared
            return min(elements, key=distance)
    if type(index) is not int or not 0 <= index < len(elements):
        raise ValueError(f"Choose a {kind} index from 0 to {len(elements) - 1}.")
    return elements[index]


def sculpt_plan(mesh, params):
    """Sample an open stroke once, always using the undeformed surface."""
    stroke = params.get("stroke")
    vertices = mesh.vertices
    if mesh.shape_keys:
        raise ValueError("Use Blender to preserve shape keys on this mesh.")
    if (not isinstance(stroke, list) or not 1 <= len(stroke) <= 32
            or any(type(i) is not int or not 0 <= i < len(vertices) for i in stroke)):
        raise ValueError("Choose 1–32 vertices for the brush path.")
    radius = number(params.get("radius"), 1e-6, 10000)
    strength = number(params.get("strength"), -radius, radius)
    if not strength:
        raise ValueError("Choose a nonzero brush displacement.")

    # Quarter-radius spacing keeps the falloff smooth between picked vertices.
    # Taking the nearest dab avoids overpainting crossings and repeated clicks.
    dabs = [vertices[stroke[0]].co.copy()]
    for index in stroke[1:]:
        start, end = dabs[-1], vertices[index].co
        steps = math.ceil((end - start).length * 4 / radius)
        if len(dabs) + steps > 2048:
            raise ValueError("Shorten this stroke or increase its radius.")
        dabs.extend(start.lerp(end, i / steps) for i in range(1, steps + 1))
    tree = KDTree(len(dabs))
    for i, point in enumerate(dabs):
        tree.insert(point, i)
    tree.balance()
    plan = {}
    for v in vertices:
        distance = tree.find(v.co)[2]
        if distance >= radius or v.normal.length_squared < 1e-10:
            continue
        t = 1 - distance / radius
        target = v.co + v.normal * (strength * t * t * (3 - 2 * t))
        if target != v.co:
            plan[v.index] = target
            if len(plan) > 32768:
                raise ValueError("Reduce the radius to affect fewer vertices.")
    if not plan:
        raise ValueError("This stroke moves no vertices. Choose a surface with normals.")
    return plan


def sculpt(mesh, params):
    plan = sculpt_plan(mesh, params)
    original = array("f", [0]) * (3 * len(mesh.vertices))
    mesh.vertices.foreach_get("co", original)
    updated = original[:]
    for i, (x, y, z) in plan.items():
        updated[i*3], updated[i*3+1], updated[i*3+2] = x, y, z
    try:
        mesh.vertices.foreach_set("co", updated)
        mesh.update()
    except Exception:
        mesh.vertices.foreach_set("co", original)
        mesh.update()
        raise


def inspect(obj, params):
    token = fingerprint(obj)
    kind = params.get("element", "vertex")
    preview = None
    if "stroke" in params:
        plan = sculpt_plan(obj.data, params)
        preview = dict(affected=len(plan), points=[
            list(plan.get(i, obj.data.vertices[i].co)) for i in params["stroke"]
        ])
    bm = bmesh.new(use_operators=False)
    try:
        bm.from_mesh(obj.data)
        item = selection(bm, kind, params.get("index", 0), params.get("point"))
        vertices = [item] if kind == "vertex" else list(item.verts)
        center = sum((v.co for v in vertices), Vector()) / len(vertices)
        paint = groups(obj)
        weights = {}
        if kind == "vertex":
            assigned = {entry.group: entry.weight for entry in obj.data.vertices[item.index].groups}
            weights = {g.name: assigned[g.index] for g in paint if g.index in assigned}
        return dict(token=token, fingerprint=token, sculpt=preview, element=kind, index=item.index, center=list(center),
                    vertices=len(bm.verts), edges=len(bm.edges), faces=len(bm.faces),
                    cage=[list(v.co) for v in vertices] if len(vertices) <= 64 else [list(center)],
                    members=[v.index for v in vertices[:64]], memberCount=len(vertices),
                    boundary=sum(e.is_boundary for e in bm.edges),
                    nonmanifold=sum(not e.is_manifold and not e.is_boundary for e in bm.edges),
                    loose=sum(not v.link_edges for v in bm.verts),
                    groups=[g.name for g in paint if not g.lock_weight], weights=weights,
                    topology=not obj.data.shape_keys, customNormals=obj.data.has_custom_normals)
    finally:
        bm.free()


def paint(obj, params):
    eligible = {g.index: g for g in groups(obj)}
    group = obj.vertex_groups.get(params.get("group", ""))
    if not group or group.lock_weight or group.index not in eligible:
        raise ValueError("Choose an unlocked weight group.")
    strength = number(params.get("weight"), 0, 1)
    radius = number(params.get("radius", 0), 0, 10000)
    normalize = params.get("normalize", False)
    index = params.get("index")
    vertices = obj.data.vertices
    if type(normalize) is not bool or type(index) is not int or not 0 <= index < len(vertices):
        raise ValueError("Check the vertex index and normalization setting.")
    origin = vertices[index].co
    # Validate the entire brush before touching Blender. Restore membership
    # (including previously absent weights) if an RNA write fails.
    plan = []
    for v in vertices if radius else [vertices[index]]:
        distance = (origin - v.co).length
        if radius and distance >= radius:
            continue
        old = {g.group: g.weight for g in v.groups if g.group in eligible}
        value = old.get(group.index, 0)
        value += (strength - value) * (1 - distance / radius if radius else 1)
        new = {group.index: value}
        if normalize:
            locked = sum(w for i, w in old.items() if eligible[i].lock_weight)
            others = {i: w for i, w in old.items() if i != group.index and not eligible[i].lock_weight}
            total = sum(others.values())
            remaining = 1 - locked - value
            if remaining < -1e-6 or (remaining > 1e-6 and not total):
                raise ValueError("Normalization needs room in other unlocked weights. Adjust the weight or disable normalization.")
            if total:
                new.update({i: max(0, remaining) * w / total for i, w in others.items()})
        for i, weight in new.items():
            if abs(old.get(i, 0) - weight) > 1e-7:
                plan.append((i, v.index, old.get(i), weight))
                if len(plan) > 32768:
                    raise ValueError("Reduce the brush radius to change fewer weights.")
    if not plan:
        raise ValueError("These vertices already have the requested weights.")
    batches = defaultdict(list)
    for i, vertex, _, weight in plan:
        batches[i, weight].append(vertex)
    try:
        for (i, weight), indices in batches.items():
            if weight:
                eligible[i].add(indices, weight, "REPLACE")
            else:
                eligible[i].remove(indices)
    except Exception:
        for i, vertex, weight, _ in plan:
            if weight is None:
                eligible[i].remove([vertex])
            else:
                eligible[i].add([vertex], weight, "REPLACE")
        raise


def apply(obj, params):
    if fingerprint(obj) != params.get("token", params.get("fingerprint")):
        raise ValueError("The mesh or its weights changed. Inspect the mesh again.")
    mesh = obj.data
    if not obj.is_editable or not mesh.is_editable or mesh.library:
        raise ValueError("Choose an editable local mesh.")
    if mesh.users > 1:
        users = bpy.data.user_map(subset=[mesh])[mesh]
        if any(isinstance(o, bpy.types.Object) and o != obj for o in users):
            raise ValueError("Make the mesh single-user in Blender before editing.")
    action, index = params.get("action"), params.get("index")
    if action == "weight":
        return paint(obj, params)
    if action == "sculpt":
        return sculpt(mesh, params)
    if mesh.shape_keys:
        raise ValueError("Use Blender to preserve shape keys on this mesh.")
    bm = bmesh.new()
    try:
        bm.from_mesh(mesh)
        if action == "move":
            kind = params.get("element")
            item = selection(bm, kind, index)
            verts = [item] if kind == "vertex" else list(item.verts)
            bmesh.ops.translate(bm, verts=verts, vec=vector(params.get("delta")))
        elif action == "extrude":
            face = selection(bm, "face", index)
            amount = number(params.get("amount"), -10000, 10000)
            if not amount or face.normal.length_squared < 1e-10:
                raise ValueError("Choose a nonzero distance and a face with area.")
            delta = face.normal * amount
            cap = bmesh.ops.extrude_discrete_faces(bm, faces=[face])["faces"][0]
            bmesh.ops.translate(bm, verts=list(cap.verts), vec=delta)
        elif action == "subdivide":
            edge = selection(bm, "edge", index)
            bmesh.utils.edge_split(edge, edge.verts[0], 0.5)
        elif action == "repair":
            tolerance = number(params.get("distance"), 1e-8, 1)
            bmesh.ops.remove_doubles(bm, verts=list(bm.verts), dist=tolerance)
            bmesh.ops.dissolve_degenerate(bm, edges=list(bm.edges), dist=tolerance)
            isolated = [v for v in bm.verts if not v.link_edges]
            if isolated:
                bmesh.ops.delete(bm, geom=isolated, context="VERTS")
        elif action != "normals":
            raise ValueError("Unsupported mesh operation.")
        if action in ("repair", "normals"):
            bmesh.ops.recalc_face_normals(bm, faces=list(bm.faces))
        if not bm.verts or (mesh.polygons and not bm.faces):
            raise ValueError("The operation would collapse the mesh.")
        bm.normal_update()
        bm.to_mesh(mesh)
    finally:
        bm.free()
