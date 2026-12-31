"""Object-mode cage editing. Stage topology on a detached BMesh and commit once."""
from array import array
from collections import defaultdict
from contextlib import ExitStack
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


def linked_objects(obj, params):
    """Additional objects the bridge must include in access checks for this edit."""
    names = params.get("links", [])
    if not isinstance(names, list) or any(not isinstance(name, str) for name in names):
        raise ValueError("Supply links as a list of mesh object names.")
    if names and params.get("action") not in (None, "shapeKey"):
        raise ValueError("Use links with the shapeKey action.")
    links = []
    seen = {obj.data}
    for name in names:
        target = bpy.context.view_layer.objects.get(name)
        if not target or target.type != "MESH" or target.data in seen:
            raise ValueError(f"Choose a distinct mesh for shape key link {name!r}.")
        seen.add(target.data)
        links.append(target)
    return links


def driver_source(key):
    """None for a free slider, an ID/path for a direct link, () for another driver."""
    animation = key.id_data.animation_data
    curve = animation and animation.drivers.find(key.path_from_id("value"))
    if not curve:
        return None
    target = direct_target(curve)
    return (target.id.session_uid, target.data_path) if target else ()


def direct_target(curve):
    driver = curve.driver
    if not curve.mute and driver.type == "AVERAGE" and len(driver.variables) == 1:
        variable = driver.variables[0]
        target = variable.targets[0]
        if variable.type == "SINGLE_PROP" and target.id:
            return target


def static_slider(curve):
    """A value copied from an unanimated shape key does not need a timeline bake."""
    target = direct_target(curve)
    return (target is not None and isinstance(target.id, bpy.types.Key)
            and target.data_path.startswith("key_blocks[") and target.data_path.endswith("].value")
            and not target.id.animation_data)


def fingerprint(obj, params=None):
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
    keys = mesh.shape_keys
    if keys:
        digest.update(repr((keys.session_uid, keys.use_relative, obj.active_shape_key_index)).encode())
        coords = array("f", [0]) * (3 * len(mesh.vertices))
        for key in keys.key_blocks:
            digest.update(repr((key.name, key.value, key.slider_min, key.slider_max, key.mute, key.lock_shape,
                                key.relative_key.name, key.vertex_group, driver_source(key))).encode())
            key.data.foreach_get("co", coords)
            digest.update(coords)
    if obj.vertex_groups:
        for vertex in mesh.vertices:
            if vertex.groups:
                digest.update(repr((vertex.index, [(g.group, g.weight) for g in vertex.groups])).encode())
    if params and "links" in params:
        for target in linked_objects(obj, params):
            digest.update(fingerprint(target).encode())
    return digest.hexdigest()


def editable_mesh(obj):
    mesh = obj.data
    if not obj.is_editable or not mesh.is_editable or mesh.library:
        raise ValueError("Choose an editable local mesh.")
    if mesh.users > 1:
        users = bpy.data.user_map(subset=[mesh])[mesh]
        if any(isinstance(o, bpy.types.Object) and o != obj for o in users):
            raise ValueError("Make the mesh single-user in Blender before editing.")


def shape_key(mesh, params, allow_new=False):
    if not allow_new and "shapeKey" not in params:
        return None
    name = params.get("shapeKey")
    if not isinstance(name, str) or not name.strip() or "\0" in name:
        raise ValueError("Supply a shapeKey name.")
    keys = mesh.shape_keys
    key = keys and keys.key_blocks.get(name)
    if (key and key == keys.reference_key) or (not keys and name == "Basis"):
        raise ValueError("Choose a shape key other than the reference key.")
    if not allow_new and not key:
        raise ValueError(f"Create shape key {name!r} with action shapeKey first.")
    return key


def shape_plan(obj, params):
    """Resolve every slider and reject conflicting drivers before adding any keys."""
    targets = []
    for target in [obj, *linked_objects(obj, params)]:
        editable_mesh(target)
        keys = target.data.shape_keys
        if keys and (not keys.is_editable or keys.library or not keys.use_relative):
            raise ValueError(f"{target.name} needs editable relative shape keys.")
        key = shape_key(target.data, params, allow_new=True)
        driver = driver_source(key) if key else None
        if target == obj:
            if driver is not None and ("value" in params or params.get("links")):
                raise ValueError("Adjust the source slider of this driven shape key.")
            source = (keys.session_uid, key.path_from_id("value")) if key else None
            value = params.get("value", key.value if key else 1.0)
        elif driver is not None and driver != source:
            raise ValueError(f"{target.name} already has another driver on this shape key.")
        number(value, key.slider_min if key else 0, key.slider_max if key else 1)
        targets.append((target, key, driver is not None))
    return targets, value


def set_shape_key(obj, params):
    targets, value = shape_plan(obj, params)
    name = params["shapeKey"]
    with ExitStack() as rollback:
        for target, key, driven in targets:
            if not key:
                if not target.data.shape_keys:
                    basis = target.shape_key_add(name="Basis", from_mix=False)
                    rollback.callback(target.shape_key_remove, basis)
                key = target.shape_key_add(name=name, from_mix=False)
                rollback.callback(target.shape_key_remove, key)
                if key.name != name:
                    raise ValueError("Choose a shorter, unique shape key name.")
            if target == obj:
                source = key
                rollback.callback(setattr, obj, "active_shape_key_index", obj.active_shape_key_index)
                obj.active_shape_key_index = obj.data.shape_keys.key_blocks.find(name)
                if key.value != value:
                    rollback.callback(setattr, key, "value", key.value)
                    key.value = value
            elif not driven:
                driver = key.driver_add("value").driver
                rollback.callback(key.driver_remove, "value")
                driver.type = "AVERAGE"
                variable = driver.variables.new()
                variable.type = "SINGLE_PROP"
                prop = variable.targets[0]
                prop.id_type = "KEY"
                prop.id = source.id_data
                prop.data_path = source.path_from_id("value")
        rollback.pop_all()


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
    "vertices: positions [[index,x,y,z],...]. move: element,index,delta XYZ, optionally radius,falloff,connected. "
    "proportional: vertex indices (or index),delta,radius,connected (optional edge distance). "
    "brush: center XYZ or vertex index,radius,brush grab (delta),inflate (normal displacement),pinch,smooth or "
    "flatten (normal XYZ),strength (default 1). sculpt: stroke of 1–32 vertex indices,radius,strength "
    "(signed local displacement up to radius for default inflate), optional brush as above. "
    "Brush/sculpt also accept local center XYZ, symmetry X and mask {indices,group,invert}. "
    "Indices restrict group weights before inversion. Brush/proportional falloff smooth,linear,constant,sharp,sphere or root. "
    "shapeKey: create/select shapeKey by name, optional slider value (new default 1) and links [object names] "
    "to drive matching keys. Study with the same links. Set shapeKey on a coordinate edit to affect only that key. "
    "Omit it to move all keys together. "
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


def connected_distances(mesh, vertices, seeds, radius):
    # Multi-source Dijkstra keeps falloff on the selected shell, even on folds.
    links = neighbors(mesh)
    distances = dict.fromkeys(seeds, 0)
    pending = [(0, i) for i in seeds]
    heapq.heapify(pending)
    while pending:
        distance, i = heapq.heappop(pending)
        if distance != distances[i]:
            continue
        origin = vertices[i].co
        for j in links[i]:
            d = distance + (origin - vertices[j].co).length
            if d < distances.get(j, radius):
                distances[j] = d
                heapq.heappush(pending, (d, j))
    return distances


def brush_mask(mesh, obj, mask):
    if not isinstance(mask, dict) or not ("indices" in mask or "group" in mask):
        raise ValueError("Supply mask indices or a vertex group.")
    invert = mask.get("invert", False)
    if type(invert) is not bool:
        raise ValueError("Choose true or false for mask invert.")
    selected = group = None
    if "indices" in mask:
        size = len(mesh.vertices)
        values = mask["indices"]
        selected = set(indices(values, size, size)) if values != [] else set()
    if "group" in mask:
        # Group names live on the object, memberships on the mesh.
        if obj is None:
            obj = next((o for o in bpy.data.objects if o.data == mesh), None)
        name = mask["group"]
        if not obj or obj.data != mesh or not isinstance(name, str) or name not in obj.vertex_groups:
            raise ValueError("Choose an existing mask vertex group on this mesh.")
        group = obj.vertex_groups[name].index

    def weight(i):
        value = 1
        if selected is not None and i not in selected:
            value = 0
        elif group is not None:
            value = next((g.weight for g in mesh.vertices[i].groups if g.group == group), 0)
        return 1 - value if invert else value

    return weight


def mirror_x(v):
    return Vector((-v.x, v.y, v.z))


def deformation(mesh, params, key, obj):
    """Plan once on the undeformed mesh or key. Preview and commit use identical targets."""
    vertices = key.data if key else mesh.vertices
    action = params.get("action", "sculpt")
    if action == "move":
        index = params.get("index")
        kind = params.get("element", "vertex")
        elements = {"vertex": mesh.vertices, "edge": mesh.edges, "face": mesh.polygons}.get(kind)
        if elements is None:
            raise ValueError("Choose a vertex, edge or face.")
        indices([index], len(elements))
        seeds = [index] if kind == "vertex" else list(elements[index].vertices)
        if "radius" in params:
            return deformation(mesh, dict(params, action="proportional", indices=seeds), key, obj)
        delta = vector(params.get("delta"))
        return {i: vertices[i].co + delta for i in seeds}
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
    normal = None
    if mode == "flatten" or (mode == "inflate" and "normal" in params):
        normal = vector(params.get("normal", [0, 0, 1])).normalized()
        if not normal.length_squared:
            raise ValueError("Choose a nonzero brush normal.")
    normals = key.normals_vertex_get() if key and mode == "inflate" and normal is None else None
    connected = params.get("connected", False)
    if type(connected) is not bool or (connected and not proportional):
        raise ValueError("Connected falloff requires a proportional edit.")
    if proportional:
        seeds = indices(params.get("indices", [params.get("index")]), len(vertices))
        if connected:
            distances = connected_distances(mesh, vertices, seeds, radius)
            return {i: vertices[i].co + delta * (strength * falloff(1 - d/radius, params.get("falloff", "smooth")))
                    for i, d in distances.items()}
        dabs = [vertices[i].co.copy() for i in seeds]
    elif "center" in params:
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
    mask = brush_mask(mesh, obj, params["mask"]) if "mask" in params else None
    symmetry = params.get("symmetry")
    if symmetry not in (None, "X"):
        raise ValueError("Choose X for local brush symmetry.")
    # Fold dabs and queries into one half-space. Overlapping passes, including
    # strokes right on the seam, contribute only once per vertex.
    tree = KDTree(len(dabs))
    for i, point in enumerate(dabs):
        tree.insert(mirror_x(point) if symmetry and point.x < 0 else point, i)
    tree.balance()
    plan = {}
    for i, v in enumerate(vertices):
        co = v.co
        left = symmetry and co.x < 0
        center, dab, distance = tree.find(mirror_x(co) if left else co)
        if distance >= radius:
            continue
        weight = mask(i) if mask else 1
        if not weight:
            continue
        if left:
            center = mirror_x(center)
        reflected = symmetry and left != (dabs[dab].x < 0)
        if mode == "grab":
            shift = mirror_x(delta) if reflected else delta
        elif normal is not None:
            axis = mirror_x(normal) if reflected else normal
            shift = axis if mode == "inflate" else axis * (center - co).dot(axis)
        elif mode == "inflate":
            shift = Vector(normals[3*i:3*i+3]) if key else v.normal
        elif mode == "pinch":
            shift = center - co
        else:
            adjacent = links[i]
            if not adjacent:
                continue
            shift = sum((vertices[j].co for j in adjacent), Vector()) / len(adjacent) - co
        influence = falloff(1 - distance/radius, params.get("falloff", "smooth"))
        plan[i] = co + shift * (strength * influence * weight)
        if symmetry and co.x == 0:
            plan[i].x = 0
    return plan


def sculpt_plan(mesh, params, obj=None):
    """Return affected index -> final local position, without touching the cage or keys."""
    key = shape_key(mesh, params)
    if key and key.lock_shape:
        raise ValueError("Unlock the selected shape key before editing.")
    vertices = key.data if key else mesh.vertices
    plan = {i: xyz for i, xyz in deformation(mesh, params, key, obj).items() if xyz != vertices[i].co}
    if not plan:
        raise ValueError("This edit moves no vertices. Check the brush, radius and surface.")
    if len(plan) > 32768 or (not key and mesh.shape_keys and len(mesh.shape_keys.key_blocks) * len(plan) > 500000):
        raise ValueError("Reduce the edit area to affect fewer vertices.")
    if any(not -100000 <= n <= 100000 for xyz in plan.values() for n in xyz):
        raise ValueError("Vertex coordinates exceed the supported range.")
    return plan


def sculpt(mesh, params, obj=None):
    plan = sculpt_plan(mesh, params, obj)
    keys = mesh.shape_keys
    if keys and (not keys.is_editable or keys.library):
        raise ValueError("Shape keys must be locally editable.")
    target = shape_key(mesh, params)
    vertices = target.data if target else mesh.vertices
    original = array("f", [0]) * (3 * len(vertices))
    vertices.foreach_get("co", original)
    updated = original[:]
    for i, (x, y, z) in plan.items():
        updated[i*3], updated[i*3+1], updated[i*3+2] = x, y, z
    # A cage displacement must preserve offsets between Basis and every expression.
    saved = []
    if keys and not target:
        for key in keys.key_blocks:
            saved.append((key, {i: key.data[i].co.copy() for i in plan}))
    try:
        for key, coords in saved:
            for i, old in coords.items():
                key.data[i].co = old + (plan[i] - mesh.vertices[i].co)
        vertices.foreach_set("co", updated)
        if target:
            keys.update_tag()
        mesh.update()
    except Exception:
        for key, coords in saved:
            for i, old in coords.items():
                key.data[i].co = old
        vertices.foreach_set("co", original)
        mesh.update()
        raise


def inspect(obj, params):
    token = fingerprint(obj, params)
    mesh = obj.data
    action = params.get("action")
    kind = params.get("element", "vertex")
    slider = None
    if action == "shapeKey":
        targets, value = shape_plan(obj, params)
        key = targets[0][1]
        slider = dict(name=params["shapeKey"], value=value, links=params.get("links", []),
                      createOn=[o.name for o, existing, _ in targets if not existing])
    else:
        key = shape_key(mesh, params)
    coords = key.data if key else mesh.vertices
    stroke = params.get("stroke", [])
    preview = None
    if ("stroke" in params or action in ("vertices", "brush", "proportional", "sculpt")
            or (action == "move" and "delta" in params)):
        plan = sculpt_plan(mesh, params, obj)
        if "stroke" in params:
            indices(stroke, len(coords), 32, repeat=True)
        preview = dict(affected=len(plan), points=[list(plan.get(i, coords[i].co)) for i in stroke],
                       positions=[[i, *xyz] for i, xyz in list(plan.items())[:64]])
    bm = bmesh.new(use_operators=False)
    try:
        if key:
            bm.from_mesh(mesh, use_shape_key=True, shape_key_index=mesh.shape_keys.key_blocks.find(key.name))
        else:
            bm.from_mesh(mesh)
        # A surface pick can lie between vertices. Keep its exact brush center,
        # but report the nearest element for membership, weights and adjacency.
        hit = params.get("center") if action in (None, "brush", "sculpt") else None
        point = params.get("point", hit if "index" not in params else None)
        item = selection(bm, kind, params.get("index", stroke[0] if stroke else 0), point)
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
        keys = mesh.shape_keys.key_blocks if mesh.shape_keys else ()
        return dict(token=token, fingerprint=token, actions=ACTIONS, sculpt=preview, shapePlan=slider,
                    shapeKey=params.get("shapeKey"), activeShapeKey=obj.active_shape_key and obj.active_shape_key.name,
                    shapeKeys=[dict(name=k.name, value=k.value, locked=k.lock_shape,
                                    driven=driver_source(k) is not None) for k in keys],
                    coordinates=[[i, *coords[i].co] for i in range(first, min(first + 128, len(coords)))],
                    element=kind, index=item.index, center=list(vector(hit) if hit is not None else center),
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
    if fingerprint(obj, params) != params.get("token", params.get("fingerprint")):
        raise ValueError("The mesh, weights or shape keys changed. Inspect the mesh again.")
    action, index = params.get("action"), params.get("index")
    if action == "shapeKey":
        return set_shape_key(obj, params)
    editable_mesh(obj)
    mesh = obj.data
    if action == "weight":
        return paint(obj, params)
    if action in ("move", "sculpt", "vertices", "brush", "proportional"):
        return sculpt(mesh, params, obj)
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
