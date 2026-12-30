"""Bounded snapshot-relative patches for unambiguous static mesh data."""
import hashlib
from array import array

import bpy

# Never traverse a production mesh on a depsgraph tick. Bound the entire
# retained baseline, including the cumulative patches sent to late joiners.
MAX_VERTICES = 8192
geometry = {}
surfaces = {}
changed = set()
remaining = MAX_VERTICES


def reset():
    global remaining
    remaining = MAX_VERTICES
    surfaces.clear()
    geometry.clear()
    changed.clear()


class ScriptUpdates:
    """Recognize simple transforms during trusted Python. Keep no RNA references."""

    def __init__(self):
        self.clear()

    def clear(self):
        self.transforms = set()
        self.rebuild = False

    def __call__(self, scene, graph):
        for change in graph.updates:
            data = change.id
            if isinstance(data, bpy.types.Object):
                uid = data.original.session_uid
                if change.is_updated_transform and not change.is_updated_geometry and not change.is_updated_shading:
                    self.transforms.add(uid)
                    continue
                if change.is_updated_geometry and uid in geometry:
                    changed.add(uid)
            # Blender tags the scene alone for active-object changes.
            elif isinstance(data, bpy.types.Scene) and not (change.is_updated_geometry
                    or change.is_updated_transform or change.is_updated_shading):
                continue
            self.rebuild = True

    def __enter__(self):
        bpy.app.handlers.depsgraph_update_post.append(self)
        return self

    def __exit__(self, *exc):
        handlers = bpy.app.handlers.depsgraph_update_post
        if self in handlers:
            handlers.remove(self)


def deformation(item):
    if (item.get("tool") == "modeling" and item["uid"] in geometry
            and item["params"].get("action") in ("move", "sculpt", "vertices", "brush", "proportional")):
        changed.add(item["uid"])
        return True
    return False


def topology(mesh):
    if len(mesh.loops) > 12 * len(mesh.vertices):
        return None
    indices = array('i', [0]) * len(mesh.loops)
    lengths = array('i', [0]) * len(mesh.polygons)
    mesh.loops.foreach_get("vertex_index", indices)
    mesh.polygons.foreach_get("loop_total", lengths)
    return hashlib.sha256(indices.tobytes() + lengths.tobytes()).digest()


def positions(mesh):
    # Blender's glTF exporter swaps Z-up into Y-up.
    return [(v.co.x, v.co.z, -v.co.y) for v in mesh.vertices]


def remember(obj, edits, counts):
    global remaining
    uid = obj.session_uid
    mesh = obj.data
    if edits.mesh_users(obj, counts) != 1:
        return
    if len(obj.material_slots) == 1:
        mat = edits.material_info(obj, counts)
        values = edits.surface(obj, counts)
        if mat and mat["uid"] and mat["editable"] and len(values) == 2:
            surfaces[uid] = (mat["uid"], dict(color=mat["color"], **values))
    if (0 < len(mesh.vertices) <= min(4096, remaining)
            and not mesh.shape_keys and len(obj.material_slots) <= 1):
        signature = topology(mesh)
        if signature is None:
            return
        points = positions(mesh)
        if len(set(points)) == len(points):
            remaining -= len(points)
            geometry[uid] = (mesh.session_uid, signature, points)


def patch(obj, info, values, delta):
    uid = obj.session_uid
    if uid in surfaces:
        mid, before = surfaces[uid]
        if (not info or info["uid"] != mid or len(values) != 2
                or not info["editable"] or len(obj.material_slots) != 1):
            surfaces.pop(uid)
        else:
            current = dict(color=info["color"], **values)
            if before != current or "surface" in delta:
                delta["surface"] = current
    if uid in geometry and uid in changed and obj.mode == "OBJECT":
        changed.discard(uid)
        mid, signature, before = geometry[uid]
        mesh = obj.data
        if (mesh.session_uid != mid or len(mesh.vertices) != len(before)
                or topology(mesh) != signature or mesh.shape_keys):
            geometry.pop(uid)
            return
        current = positions(mesh)
        if before != current or "geometry" in delta:
            delta["geometry"] = dict(before=before, after=current)
