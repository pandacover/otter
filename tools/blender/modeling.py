"""Object-mode cage editing. Stage topology on a detached BMesh and commit once."""
from array import array
from collections import defaultdict
import hashlib
import heapq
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
    digest.update(repr((obj.session_uid, mesh.session_uid, mesh.has_custom_normals,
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
    if mesh.shape_keys:
        digest.update(str(mesh.shape_keys.session_uid).encode())
        coords = array("f", [0]) * (3 * len(mesh.vertices))
        for key in mesh.shape_keys.key_blocks:
            key.data.foreach_get("co", coords)
            digest.update(coords)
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


ACTIONS = (
    "Use the latest token and object-local XYZ. Study element (vertex/edge/face) with index or nearest point, "
    "firstVertex for pages of 128 coordinates [index,x,y,z]. Study with action and arguments to preview a deformation. "
    "vertices: positions [[index,x,y,z],...]. move: element,index,delta XYZ. "
    "proportional: vertex indices (or index),delta,radius,connected (optional edge distance). "
    "brush: center XYZ or vertex index,radius,brush grab (delta),inflate (normal displacement),pinch,smooth or "
    "flatten (normal XYZ),strength (default 1). sculpt: stroke of 1–32 vertex indices,radius,strength "
    "(signed local displacement up to radius for default inflate), optional brush as above. "
    "Brush/proportional falloff smooth,linear,constant,sharp,sphere or root. Coordinates move all shape keys together. "
    "Topology on unkeyed meshes: fill (ordered vertices),merge (vertices, optional center XYZ),delete,dissolve,bevel "
    "(edges or vertices,amount,segments 1–16) take element and indices. subdivide: edge index. extrude: face index,amount. "
    "repair: distance. normals: recalculate. weight: vertex index,group,weight 0–1, optional radius,normalize."
)


def indices(values, size, limit=32768, repeat=False):
    if (not isinstance(values, list) or not 1 <= len(values) <= limit
            or any(type(i) is not int or not 0 <= i < size for i in values)
            or (not repeat and len(set(values)) != len(values))):
        raise ValueError(f"Choose 1–{limit} valid indices in the range 0–{size - 1}."
                         + ("" if repeat else " Duplicates are not allowed."))
    return values


def falloff(t, kind):
    if kind == "smooth":
        return t * t * (3 - 2 * t)
    if kind == "constant":
        return 1
    if kind == "linear":
        return t
    if kind == "sharp":
        return t * t
    if kind == "sphere":
        return math.sqrt(t * (2 - t))
    if kind == "root":
        return math.sqrt(t)
    raise ValueError("Choose smooth, constant, linear, sharp, sphere or root falloff.")


def neighbors(mesh):
    links = defaultdict(list)
    for edge in mesh.edges:
        a, b = edge.vertices
        links[a].append(b)
        links[b].append(a)
    return links


def connected_distances(mesh, seeds, radius):
    # Multi-source Dijkstra keeps falloff on the selected shell, even on folds.
    links = neighbors(mesh)
    distances = dict.fromkeys(seeds, 0)
    pending = [(0, i) for i in seeds]
    heapq.heapify(pending)
    while pending:
        distance, i = heapq.heappop(pending)
        if distance != distances[i]:
            continue
        origin = mesh.vertices[i].co
        for j in links[i]:
            d = distance + (origin - mesh.vertices[j].co).length
            if d < distances.get(j, radius):
                distances[j] = d
                heapq.heappush(pending, (d, j))
    return distances


def deformation(mesh, params):
    """Plan once on the undeformed mesh. Preview and commit use identical targets."""
    vertices = mesh.vertices
    action = params.get("action", "sculpt")
    if action == "vertices":
        positions = params.get("positions")
        if not isinstance(positions, list) or any(not isinstance(row, list) or len(row) != 4 for row in positions):
            raise ValueError("Supply positions as [index, x, y, z] rows.")
        indices([row[0] for row in positions], len(vertices))
        return {i: vector(xyz) for i, *xyz in positions}
    proportional = action == "proportional"
    radius = number(params.get("radius"), 1e-6, 100000)
    strength = number(params.get("strength", 1), -10000, 10000)
    mode = "grab" if proportional else params.get("brush", "inflate" if action == "sculpt" else "grab")
    if action == "sculpt" and mode == "inflate":
        number(params.get("strength"), -radius, radius)
    if mode not in ("grab", "inflate", "smooth", "pinch", "flatten") or not strength:
        raise ValueError("Choose a supported brush and nonzero strength.")
    delta = vector(params.get("delta")) if mode == "grab" else None
    links = neighbors(mesh) if mode == "smooth" else None
    normal = vector(params.get("normal", [0, 0, 1])).normalized() if mode == "flatten" else None
    if normal is not None and not normal.length_squared:
        raise ValueError("Choose a nonzero plane normal.")
    connected = params.get("connected", False)
    if type(connected) is not bool or (connected and not proportional):
        raise ValueError("Connected falloff requires a proportional edit.")
    if proportional:
        seeds = indices(params.get("indices", [params.get("index")]), len(vertices))
        if connected:
            distances = connected_distances(mesh, seeds, radius)
            return {i: vertices[i].co + delta * (strength * falloff(1 - d/radius, params.get("falloff", "smooth")))
                    for i, d in distances.items()}
        dabs = [vertices[i].co.copy() for i in seeds]
    elif action == "brush" and "center" in params:
        dabs = [vector(params["center"])]
    else:
        stroke = indices(params.get("stroke", [params.get("index")]) if action == "brush" else params.get("stroke"),
                         len(vertices), 32, repeat=True)
        # Use the nearest dab so retracing a stroke doesn't double its height.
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
        center, _, distance = tree.find(v.co)
        if distance >= radius:
            continue
        if mode == "grab":
            shift = delta
        elif mode == "inflate":
            shift = v.normal
        elif mode == "flatten":
            shift = normal * (center - v.co).dot(normal)
        elif mode == "pinch":
            shift = center - v.co
        else:
            adjacent = links[v.index]
            if not adjacent:
                continue
            shift = sum((vertices[i].co for i in adjacent), Vector()) / len(adjacent) - v.co
        influence = falloff(1 - distance/radius, params.get("falloff", "smooth"))
        plan[v.index] = v.co + shift * (strength * influence)
    return plan


def sculpt_plan(mesh, params):
    plan = {i: xyz for i, xyz in deformation(mesh, params).items() if xyz != mesh.vertices[i].co}
    if not plan:
        raise ValueError("This edit moves no vertices. Check the brush, radius and surface.")
    if len(plan) > 32768 or (mesh.shape_keys and len(mesh.shape_keys.key_blocks) * len(plan) > 500000):
        raise ValueError("Reduce the edit area to affect fewer vertices.")
    if any(not -100000 <= n <= 100000 for xyz in plan.values() for n in xyz):
        raise ValueError("Vertex coordinates exceed the supported range.")
    return plan


def sculpt(mesh, params):
    plan = sculpt_plan(mesh, params)
    original = array("f", [0]) * (3 * len(mesh.vertices))
    mesh.vertices.foreach_get("co", original)
    updated = original[:]
    for i, (x, y, z) in plan.items():
        updated[i*3], updated[i*3+1], updated[i*3+2] = x, y, z
    # A cage displacement must preserve offsets between Basis and every expression.
    keys = mesh.shape_keys
    saved = []
    if keys:
        if not keys.is_editable or keys.library:
            raise ValueError("Shape keys must be locally editable.")
        for key in keys.key_blocks:
            saved.append((key, {i: key.data[i].co.copy() for i in plan}))
    try:
        for key, coords in saved:
            for i, old in coords.items():
                key.data[i].co = old + (plan[i] - mesh.vertices[i].co)
        mesh.vertices.foreach_set("co", updated)
        mesh.update()
    except Exception:
        for key, coords in saved:
            for i, old in coords.items():
                key.data[i].co = old
        mesh.vertices.foreach_set("co", original)
        mesh.update()
        raise


def inspect(obj, params):
    token = fingerprint(obj)
    kind = params.get("element", "vertex")
    preview = None
    if "stroke" in params or params.get("action") in ("vertices", "brush", "proportional", "sculpt"):
        plan = sculpt_plan(obj.data, params)
        stroke = params.get("stroke", [])
        if "stroke" in params:
            indices(stroke, len(obj.data.vertices), 32, repeat=True)
        preview = dict(affected=len(plan), points=[list(plan.get(i, obj.data.vertices[i].co)) for i in stroke],
                       positions=[[i, *xyz] for i, xyz in list(plan.items())[:64]])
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
        first = params.get("firstVertex", vertices[0].index)
        if type(first) is not int or not 0 <= first <= len(bm.verts):
            raise ValueError("Choose a valid firstVertex offset.")
        return dict(token=token, fingerprint=token, actions=ACTIONS, sculpt=preview,
                    coordinates=[[v.index, *v.co] for v in obj.data.vertices[first:first + 128]],
                    element=kind, index=item.index, center=list(center),
                    adjacentEdges=sorted({e.index for v in vertices for e in v.link_edges})[:128],
                    adjacentFaces=sorted({f.index for v in vertices for f in v.link_faces})[:128],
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


def topology(bm, action, params):
    kind = params.get("element", "edge" if action == "bevel" else "vertex")
    elements = {"vertex": bm.verts, "edge": bm.edges, "face": bm.faces}.get(kind)
    if elements is None or (action in ("fill", "merge") and kind != "vertex") or (action == "bevel" and kind == "face"):
        raise ValueError("Choose an element type supported by this operation.")
    elements.ensure_lookup_table()
    items = [elements[i] for i in indices(params.get("indices"), len(elements), 4096)]
    if action == "fill":
        if len(items) < 3 or bm.faces.get(items):
            raise ValueError("Choose three or more ordered vertices without an existing face.")
        face = bm.faces.new(items)
        if face.calc_area() <= 0:
            raise ValueError("The new face must have area.")
    elif action == "merge":
        if len(items) < 2:
            raise ValueError("Choose two or more vertices to merge.")
        center = (vector(params["center"]) if "center" in params else
                  sum((v.co for v in items), Vector()) / len(items))
        bmesh.ops.pointmerge(bm, verts=items, merge_co=center)
    elif action == "delete":
        context = {"vertex": "VERTS", "edge": "EDGES", "face": "FACES"}[kind]
        bmesh.ops.delete(bm, geom=items, context=context)
    elif action == "dissolve":
        if kind == "vertex":
            bmesh.ops.dissolve_verts(bm, verts=items)
        elif kind == "edge":
            bmesh.ops.dissolve_edges(bm, edges=items)
        else:
            bmesh.ops.dissolve_faces(bm, faces=items)
    elif action == "bevel":
        amount = number(params.get("amount"), 1e-8, 10000)
        segments = params.get("segments", 1)
        if type(segments) is not int or not 1 <= segments <= 16 or len(items) * segments**2 > 32768:
            raise ValueError("Choose 1–16 bevel segments on a smaller selection.")
        result = bmesh.ops.bevel(bm, geom=items, offset=amount, segments=segments, clamp_overlap=True,
                                 affect="VERTICES" if kind == "vertex" else "EDGES")
        if not result["verts"]:
            raise ValueError("Choose vertices or manifold edges that can be beveled.")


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
    if action in ("sculpt", "vertices", "brush", "proportional"):
        return sculpt(mesh, params)
    if action == "move":
        kind = params.get("element", "vertex")
        elements = {"vertex": mesh.vertices, "edge": mesh.edges, "face": mesh.polygons}.get(kind)
        if elements is None:
            raise ValueError("Choose a vertex, edge or face.")
        indices([index], len(elements))
        seeds = [index] if kind == "vertex" else list(elements[index].vertices)
        if "radius" in params:
            return sculpt(mesh, dict(params, action="proportional", indices=seeds))
        delta = vector(params.get("delta"))
        return sculpt(mesh, dict(action="vertices", positions=[[i, *(mesh.vertices[i].co + delta)] for i in seeds]))
    if mesh.shape_keys:
        raise ValueError("Use Blender to preserve shape keys on this mesh.")
    bm = bmesh.new()
    try:
        bm.from_mesh(mesh)
        if action in ("fill", "merge", "delete", "dissolve", "bevel"):
            topology(bm, action, params)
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
        if len(bm.verts) > 150000 or len(bm.edges) > 400000 or sum(len(f.verts) for f in bm.faces) > 600000:
            raise ValueError("This edit would exceed the mesh inspection limits.")
        bm.normal_update()
        bm.to_mesh(mesh)
        mesh.update()
    finally:
        bm.free()
