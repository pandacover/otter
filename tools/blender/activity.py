"""Read bounded, world-space tool targets without evaluating or changing a scene."""
import math

import bpy
from mathutils import Vector


def _sample(obj, kind, detail, coords, radius=None):
    matrix = obj.matrix_world
    points = [list(matrix @ co) for co in coords]
    if not points or not all(math.isfinite(n) for point in points for n in point):
        return None
    target = dict(kind=kind, detail=detail[:100], points=points)
    if radius is not None:
        if type(radius) not in (int, float) or not 0 <= radius <= 10000:
            return None
        # Brushes are defined in cage space. Under uneven scaling show the
        # largest axis of the transformed brush rather than a local radius.
        target["radius"] = radius * max(matrix.to_scale())
        if not math.isfinite(target["radius"]):
            return None
    return target


def _cage(obj, p, result):
    mesh = obj.data
    action = p.get("action")
    name = p.get("shapeKey")
    suffix = f" · {name}" if name else ""
    if action == "shapeKey":
        return _sample(obj, "object", "Shape key" + suffix, [Vector()])

    if action == "brush" and ("center" in p or "pixel" in p or "pin" in p):
        label = "Brush" + suffix
        if "pixel" in p:
            x, y = p["pixel"]
            label += f" · pixel ({x}, {y})"
        elif "pin" in p:
            label += " · pin"
        # A pick may still be unresolved before execution. Its nearest vertex
        # and the default inspection index are not the brush center.
        if "center" not in p:
            return _sample(obj, "object", label, [Vector()])
        x, y, z = p["center"]
        label += f" · center ({x:.6g}, {y:.6g}, {z:.6g})"
        return _sample(obj, "brush", label, [Vector((x, y, z))], p["radius"])

    key = mesh.shape_keys.key_blocks.get(name) if name and mesh.shape_keys else None
    vertices = key.data if key else mesh.vertices
    if action in ("sculpt", "brush") or p.get("stroke"):
        path = p.get("stroke", [p.get("index")] if action == "brush" else None)
        if not isinstance(path, list) or not 1 <= len(path) <= 32:
            return None
        if not all(type(i) is int and 0 <= i < len(mesh.vertices) for i in path):
            return None
        label = "Sculpt" if action else "Preview sculpt"
        if action == "brush":
            label = f"Brush vertex {path[0]}" if len(path) == 1 else "Brush"
        return _sample(obj, "brush", label + suffix, (vertices[i].co for i in path), p["radius"])

    kind = {"extrude": "face", "subdivide": "edge", "weight": "vertex"}.get(
        action, p.get("element", "vertex"))
    index = p.get("index", 0)
    # Reuse the nearest-element answer from modeling.inspect. Repeating
    # that hit test here would require a second full mesh traversal.
    if not action and p.get("point") is not None:
        if not result:
            return None
        kind, index = result["element"], result["index"]
    elements = {"vertex": vertices, "edge": mesh.edges, "face": mesh.polygons}.get(kind)
    if elements is None or type(index) is not int or not 0 <= index < len(elements):
        return None
    item = elements[index]
    if action == "weight":
        return _sample(obj, "brush", "Paint weights · " + p["group"], [item.co], p.get("radius", 0))
    if kind == "face" and item.loop_total > 64:
        # Never truncate a polygon into an incorrect closed outline.
        return None
    coords = [item.co] if kind == "vertex" else (vertices[i].co for i in item.vertices)
    return _sample(obj, kind, f"{(action or 'inspect').capitalize()} {kind} {index}{suffix}", coords)


def sample(cmd, result=None):
    """A missing or malformed target must never prevent the underlying command."""
    try:
        objects = bpy.context.view_layer.objects
        obj = objects.get(cmd["name"])
        if not obj or obj.session_uid != cmd["uid"]:
            return None
        params = cmd.get("params", {})
        edit = cmd.get("edit", {})
        op = cmd["op"]
        tool = cmd.get("tool")
        action = params.get("action")
        if tool == "modeling" and action not in ("repair", "normals"):
            if obj.type != "MESH" or obj.mode != "OBJECT":
                return None
            sample = _cage(obj, params, result)
            # A pose can move the visible surface away from its editable cage.
            if sample and cmd.get("hit"):
                sample.update(points=[cmd["hit"]["world"]], frame=cmd["hit"]["frame"])
            return sample

        bone = edit.get("bone") or params.get("bone") or cmd.get("curveBone") or cmd.get("bone")
        if not bone and tool == "rigging" and op == "study" and obj.type == "ARMATURE":
            active = obj.data.bones.active
            if active and active.select:
                bone = active.name
        verb = edit.get("kind") or action or op
        label = {"details": "Inspect", "study": "Inspect", "location": "Move",
                 "rotation": "Rotate", "ik": "IK", "fk": "FK"}.get(verb, verb.capitalize())
        if bone:
            # A grip names the prop as its subject and the armature as its target.
            rig = obj if obj.type == "ARMATURE" else objects.get(params.get("target", ""))
            if not rig or rig.type != "ARMATURE":
                return None
            pose = rig.pose.bones.get(bone)
            if not pose:
                return None
            return _sample(rig, "bone", f"{label} · {bone}", [pose.head, pose.tail])

        if tool and not action:
            label += f" · {tool}"
        return _sample(obj, "object", label, [Vector()])
    except (KeyError, AttributeError, TypeError, ValueError, IndexError, ReferenceError,
            RuntimeError, OverflowError):
        # RNA references can disappear between observing a command and its result.
        return None
