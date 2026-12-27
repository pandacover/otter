"""Object-local Blender edits. Keep only plain values between timer ticks.

RNA references become invalid when the user reloads, deletes or undoes.
Selective undo compares the affected channel, never restores a whole scene.
"""
import hashlib
import math
import re
from array import array
from bisect import bisect_left
from collections import deque

import bpy
from mathutils import Color, Euler, Quaternion

# Assigned by the session loader, which never adds the session directory
# to the user's Python path.
modifiers = None
history = deque(maxlen=64)
channels = ("location", "rotation", "scale")
key_edits = ("key", "unkey", "keys", "moveKey", "interpolation")
surface_channels = ("metallic", "roughness")


def shader_input(mat, name):
    if not mat.node_tree:
        return None
    shaders = [n for n in mat.node_tree.nodes if n.type == "BSDF_PRINCIPLED"]
    return shaders[0].inputs.get(name) if len(shaders) == 1 else None


def base_color(mat):
    return shader_input(mat, "Base Color")


def mesh_users(obj, counts):
    # In Blender 5.3 exporting a mesh with applied modifiers can increase
    # Mesh.users even though no new object references the mesh. Count actual
    # object references, never decrement Blender's internal user counter.
    if obj.data.users <= 1:
        return obj.data.users
    if counts is not None:
        return counts[obj.data.session_uid]
    refs = bpy.data.user_map(subset=[obj.data])[obj.data]
    return sum(isinstance(v, bpy.types.Object) for v in refs)


def surface(obj, counts=None):
    """Only expose scalar controls that a guarded write can actually change."""
    mat = obj.active_material if obj.type == "MESH" else None
    if (not mat or not obj.is_editable or not obj.data.is_editable or not mat.is_editable
            or mat.users != 1 or mesh_users(obj, counts) != 1 or mat.animation_data
            or (mat.node_tree and mat.node_tree.animation_data)):
        return {}
    values = {}
    for channel in surface_channels:
        socket = shader_input(mat, channel.title())
        if not mat.node_tree:
            values[channel] = getattr(mat, channel)
        elif socket is not None and not socket.is_linked:
            values[channel] = socket.default_value
    return values


def read_surface(obj, channel):
    if channel not in surface(obj):
        raise ValueError("Choose a single-user material with an unlinked editable input.")
    mat = obj.active_material
    socket = shader_input(mat, channel.title())
    return (mat.session_uid, getattr(mat, channel), socket.default_value if socket else None)


def write_surface(obj, channel, viewport, shader):
    mat = obj.active_material
    socket = shader_input(mat, channel.title())
    if socket:
        socket.default_value = shader
    setattr(mat, channel, viewport)


def material_info(obj, counts=None):
    if not obj or obj.type != "MESH":
        return None
    mat = obj.active_material
    users = mesh_users(obj, counts)
    editable = obj.mode == "OBJECT" and obj.is_editable and obj.data.is_editable
    if mat is None:
        return dict(name="New material", color="#cccccc", users=users,
                    uid=0, editable=editable and users == 1)
    socket = base_color(mat)
    editable = editable and mat.is_editable and (not mat.node_tree or
                (socket is not None and not socket.is_linked))
    rgb = Color((socket.default_value if socket else mat.diffuse_color)[:3])
    color = "#" + "".join(f"{max(0, min(255, round(n * 255))):02x}" for n in rgb.from_scene_linear_to_srgb())
    return dict(name=mat.name, color=color, users=max(mat.users, users),
                uid=mat.session_uid, editable=bool(editable))


def colors(obj):
    mat = obj.active_material
    if not mat:
        return None
    socket = base_color(mat)
    return (mat.session_uid, tuple(mat.diffuse_color),
            tuple(socket.default_value) if socket else None)


def set_colors(obj, value):
    _, diffuse, socket = value
    if socket:
        base_color(obj.active_material).default_value = socket
    obj.active_material.diffuse_color = diffuse


def attribute(target, channel):
    if channel != "rotation":
        return channel
    return {"QUATERNION": "rotation_quaternion", "AXIS_ANGLE": "rotation_axis_angle"}.get(
        target.rotation_mode, "rotation_euler")


def angles(target):
    mode = target.rotation_mode
    if mode == "QUATERNION":
        return target.rotation_quaternion.to_euler()
    if mode == "AXIS_ANGLE":
        angle, *axis = target.rotation_axis_angle
        return Quaternion(axis, angle).to_euler()
    if mode == "XYZ":
        return target.rotation_euler
    return target.rotation_euler.to_quaternion().to_euler()


def transform(target):
    return dict(location=tuple(target.location), rotation=tuple(map(math.degrees, angles(target))),
                scale=tuple(target.scale))


def components(target, channel, value):
    if (not isinstance(value, list) or len(value) != 3 or
            not all(type(n) in (int, float) and abs(n) <= 1e6 for n in value)):
        raise ValueError("Expected three finite components within ±1,000,000.")
    if channel != "rotation":
        return value
    rotation = Euler(tuple(map(math.radians, value)))
    mode = target.rotation_mode
    if mode == "XYZ":
        return rotation
    quat = rotation.to_quaternion()
    if mode == "QUATERNION":
        quat.make_compatible(target.rotation_quaternion)
        return quat
    if mode == "AXIS_ANGLE":
        return (quat.angle, *quat.axis)
    return quat.to_euler(mode, target.rotation_euler)


def curves(obj):
    data = obj.animation_data
    action = data and data.action
    if not action:
        return ()
    if not hasattr(action, "layers"):
        return action.fcurves
    if not action.layers or not action.layers[0].strips or not data.action_slot:
        return ()
    bag = action.layers[0].strips[0].channelbag(data.action_slot)
    return bag.fcurves if bag else ()


def fingerprint(fcurves):
    # Bulk RNA reads avoid crossing the Python boundary for every key.
    digest = hashlib.blake2s(digest_size=16)
    for fc in fcurves:
        digest.update(repr((fc.data_path, fc.array_index, fc.lock, fc.mute)).encode())
        points = fc.keyframe_points
        if not points:
            continue
        xy = array("f", [0]) * (2 * len(points))
        for field in ("co", "handle_left", "handle_right"):
            points.foreach_get(field, xy)
            digest.update(xy)
        enums = array("i", [0]) * len(points)
        for field in ("interpolation", "handle_left_type", "handle_right_type", "easing", "type"):
            points.foreach_get(field, enums)
            digest.update(enums)
        values = array("f", [0]) * len(points)
        for field in ("amplitude", "back", "period"):
            points.foreach_get(field, values)
            digest.update(values)
    return digest.hexdigest()


def stamp(obj, surface_values=None):
    data = obj.animation_data
    action = data and data.action
    digest = hashlib.blake2s(digest_size=16)
    digest.update(repr((obj.session_uid, obj.name,
                        colors(obj) if obj.type == "MESH" else None,
                        surface_values if surface_values is not None else surface(obj),
                        obj.data.session_uid if obj.data else None,
                        modifiers.signature(obj) if obj.type == "MESH" else None,
                        action.session_uid if action else None)).encode())

    def add(target):
        digest.update(repr((target.name, target.rotation_mode, tuple(target.location),
                            tuple(getattr(target, attribute(target, "rotation"))),
                            tuple(target.scale))).encode())
    add(obj)
    if obj.pose:
        for bone in obj.pose.bones:
            add(bone)
    if action:
        digest.update(fingerprint(curves(obj)).encode())
    return at_frame(digest.hexdigest(), bpy.context.scene.frame_current_final)


def at_frame(version, frame):
    # Update cached objects on a scrub without walking the entire rig again.
    return f"{version.partition(':')[0]}:{frame}"


def resolve(cmd):
    obj = bpy.context.view_layer.objects.get(cmd["name"])
    if obj is None or obj.session_uid != cmd["uid"]:
        raise ValueError("Object changed or unavailable. Inspect the scene again.")
    return obj


def curve_details(obj, target, channel, samples):
    """Read Blender's actual interpolation without changing the scene frame."""
    if channel not in channels:
        raise ValueError("Unknown animation channel.")
    attr = attribute(target, channel)
    path = target.path_from_id(attr)
    active = {fc.array_index: fc for fc in curves(obj)
              if fc.data_path == path and fc.keyframe_points}
    interpolation = {}
    for fc in active.values():
        for p in fc.keyframe_points[:257]:
            interpolation.setdefault(p.co.x, set()).add(p.interpolation)
    frames = sorted(interpolation)[:256]
    raw = tuple(getattr(target, attr))
    mode = target.rotation_mode
    previous = None

    def evaluate(frame):
        nonlocal previous
        value = [active[i].evaluate(frame) if i in active else n for i, n in enumerate(raw)]
        if channel == "rotation":
            if mode == "QUATERNION":
                angles = Quaternion(value).to_euler()
            elif mode == "AXIS_ANGLE":
                angles = Quaternion(value[1:], value[0]).to_euler()
            elif mode != "XYZ":
                angles = Euler(value, mode).to_quaternion().to_euler()
            else:
                return list(map(math.degrees, value))
            if previous is not None:
                angles.make_compatible(previous)
            previous = angles
            return list(map(math.degrees, angles))
        return value

    result = dict(curve=[])
    if len(interpolation) > 256:
        result["curveTruncated"] = True
    if samples:
        result["curveSamples"] = []
    # Include every key and up to 511 intervals. Never sample the duration
    # one frame at a time since adjacent keys can be many hours apart.
    steps = max(1, min(64, 511 // max(1, len(frames) - 1)))
    for i, frame in enumerate(frames):
        kinds = interpolation[frame]
        mode_name = next(iter(kinds)) if len(kinds) == 1 else "MIXED"
        value = evaluate(frame)
        result["curve"].append(dict(frame=frame, value=value, interpolation=mode_name))
        if samples:
            result["curveSamples"].append(dict(frame=frame, value=value))
            if i + 1 < len(frames):
                span = frames[i + 1] - frame
                for j in range(1, steps):
                    t = frame + span * j / steps
                    if mode_name == "CONSTANT":
                        result["curveSamples"].append(dict(frame=frames[i + 1], value=value))
                        break
                    result["curveSamples"].append(dict(frame=t, value=evaluate(t)))
    return result


def details(cmd):
    obj = resolve(cmd)
    offset = cmd.get("offset", 0)
    if type(offset) != int or offset < 0:
        raise ValueError("Expected a non-negative bone offset.")
    paths = {}
    for fc in curves(obj):
        paths.setdefault(fc.data_path, []).append(fc)

    def describe(target):
        keys = {}
        for channel in channels:
            path = target.path_from_id(attribute(target, channel))
            keys[channel] = sorted({p.co.x for fc in paths.get(path, ())
                                    for p in fc.keyframe_points[:257]})
        result = dict(name=target.name, keys=keys, **transform(target))
        if any(len(values) > 256 for values in keys.values()):
            result["truncated"] = True
            result["keys"] = {k: values[:256] for k, values in keys.items()}
        return result

    result = dict(uid=obj.session_uid, stamp=stamp(obj), bones=[], **describe(obj), **surface(obj))
    if cmd.get("bone"):
        bone = obj.pose and obj.pose.bones.get(cmd["bone"])
        if not bone:
            raise ValueError("Bone not found on this object.")
        result["bones"] = [describe(bone)]
    elif obj.pose:
        result["bones"] = [describe(b) for b in obj.pose.bones[offset:offset + 64]]
        if offset + 64 < len(obj.pose.bones):
            result["nextOffset"] = offset + 64
    if cmd.get("channel"):
        name = cmd.get("curveBone") or cmd.get("bone")
        target = obj if not name else (obj.pose and obj.pose.bones.get(name))
        if not target:
            raise ValueError("Bone not found on this object.")
        result.update(curve_details(obj, target, cmd["channel"], cmd.get("actor") in (None, "You")))
    return result


def editable_channel(obj, edit):
    if not obj.is_editable:
        raise ValueError("Read-only object.")
    if edit["kind"] == "color":
        info = material_info(obj)
        if not info or not info["editable"] or not info["uid"] or info["users"] != 1:
            raise ValueError("Choose an existing single-user, editable material.")
        return obj, "color"
    if edit["kind"] in surface_channels:
        return obj, edit["kind"]
    channel = edit["channel"] if edit["kind"] in key_edits else edit["kind"]
    if channel not in channels:
        raise ValueError("Unsupported transform channel.")
    target = obj
    if edit.get("bone"):
        target = obj.pose and obj.pose.bones.get(edit["bone"])
        if not target or not obj.data.is_editable:
            raise ValueError("Missing or read-only pose bone.")
    if any(getattr(target, "lock_" + channel)) or (channel == "rotation" and
            target.lock_rotations_4d and target.lock_rotation_w):
        raise ValueError("Transform is locked in Blender.")
    attr = attribute(target, channel)
    data = obj.animation_data
    if data:
        if data.use_tweak_mode or (data.use_nla and data.nla_tracks):
            raise ValueError("Edit NLA tracks in Blender.")
        if any(fc.data_path == target.path_from_id(attr) for fc in data.drivers):
            raise ValueError("Cannot edit a driven property.")
    return target, attr


def tracks(obj, target, attr):
    data = obj.animation_data
    action = data and data.action
    if action and (not action.is_editable or action.users - int(action.use_fake_user) > 1 or
                   not hasattr(action, "fcurve_ensure_for_datablock") or len(action.layers) > 1):
        raise ValueError("Key edits need a single-user editable Blender action with one layer.")
    path = target.path_from_id(attr)
    selected = {fc.array_index: fc for fc in curves(obj) if fc.data_path == path}
    for fc in selected.values():
        if (fc.lock or fc.mute or fc.sampled_points or fc.modifiers or
                (fc.group and (fc.group.lock or fc.group.mute))):
            raise ValueError("Locked, muted, sampled or modified curves must be edited in Blender.")
    return selected


def point_at(fc, frame):
    if fc:
        points = fc.keyframe_points
        pos = bisect_left(points, frame - 0.01, key=lambda p: p.co.x)
        if pos < len(points) and abs(points[pos].co.x - frame) < 0.01:
            if (points[pos].co.x != frame or
                    (pos + 1 < len(points) and points[pos + 1].co.x - frame < 0.01)):
                raise ValueError("A subframe key is too close to this frame.")
            return points[pos]
    return None


point_fields = ("type", "interpolation", "easing", "amplitude", "back", "period",
                "handle_left_type", "handle_right_type")


def read_key(fc, frame):
    p = point_at(fc, frame)
    if p is None:
        return None
    return dict(value=p.co.y, **{field: getattr(p, field) for field in point_fields})


def write_keys(obj, target, attr, keys, handles=None, move=None):
    data = obj.animation_data_create()
    if not data.action:
        data.action = bpy.data.actions.new(obj.name + "Action")
    action = data.action
    selected = tracks(obj, target, attr)
    for i in range(len(getattr(target, attr))):
        fc = selected.get(i)
        if move:
            p = point_at(fc, move[0])
            if p:
                # Moving the control point shifts both handle positions, keeping
                # manually authored tangents and per-point data attached.
                p.co_ui = (move[1], p.co.y)
        for frame, row in keys.items():
            key = row[i]
            p = point_at(fc, frame)
            if key is None:
                if p:
                    fc.keyframe_points.remove(p, fast=True)
                continue
            if fc is None:
                fc = action.fcurve_ensure_for_datablock(
                    obj, target.path_from_id(attr), index=i, group_name=target.name)
            if p is None:
                p = fc.keyframe_points.insert(frame, key["value"], options={"FAST"})
            elif "value" in key and key["value"] != p.co.y:
                p.co_ui = (frame, key["value"])
            for name, value in key.items():
                if name != "value":
                    setattr(p, name, value)
        if fc is None:
            continue
        if not fc.keyframe_points and handles is not None and i not in handles:
            curves(obj).remove(fc)
            continue
        fc.update()
        if handles and i in handles:
            for field, xy in handles[i].items():
                fc.keyframe_points.foreach_set(field, xy)
    action.update_tag()
    bpy.context.view_layer.update()


def key_guard(obj, target, attr):
    data = obj.animation_data
    selected = tracks(obj, target, attr)
    # Scrubbing changes raw values. Distinguish those evaluations from
    # unkeyed pose overrides, which an undo must not overwrite.
    frame = bpy.context.scene.frame_current_final
    raw = tuple(None if i in selected and selected[i].keyframe_points and
                math.isclose(n, selected[i].evaluate(frame), rel_tol=1e-5, abs_tol=1e-6)
                else n for i, n in enumerate(getattr(target, attr)))
    return (data.action.session_uid if data and data.action else None,
            fingerprint(selected.values()), raw)


def release_empty_action(obj, created):
    # A first key creates an action. Leaving it assigned after undo would
    # permanently force animation export and disable simple transform updates.
    if not created:
        return
    data = obj.animation_data
    action = data.action
    if (not action or action.name != created[0] or action.users != 1 or action.use_fake_user
            or action.pose_markers or action.keys() or data.nla_tracks or data.drivers
            or len(action.slots) != 1 or len(action.layers) != 1 or
            len(action.layers[0].strips) != 1 or curves(obj)):
        return
    data.action = None
    if not created[1]:
        obj.animation_data_clear()
    if action.users == 0:
        bpy.data.actions.remove(action, do_unlink=False)


def key_plan(target, attr, edit, selected):
    """Validate all source and destination frames before touching any curve."""
    scene = bpy.context.scene
    count = len(getattr(target, attr))
    before = {}
    keys = {}
    kind = edit["kind"]

    def remember(frame):
        if type(frame) != int or not scene.frame_start <= frame <= scene.frame_end:
            raise ValueError("Frame outside the scene range.")
        if frame in before:
            raise ValueError("Each key must have its own frame.")
        before[frame] = [read_key(selected.get(i), frame) for i in range(count)]
        return before[frame]

    if kind in ("key", "keys"):
        points = [edit] if kind == "key" else edit["points"]
        if not isinstance(points, list) or not 1 <= len(points) <= 32:
            raise ValueError("Expected 1 to 32 keys.")
        previous = None
        for point in sorted(points, key=lambda p: p["frame"]):
            frame = point["frame"]
            remember(frame)
            value = components(target, edit["channel"], point["value"])
            if attr == "rotation_quaternion":
                if previous is not None:
                    value.make_compatible(previous)
                previous = value
            keys[frame] = [dict(value=n) for n in value]
    else:
        frame = edit["frame"]
        source = remember(frame)
        if not any(source):
            raise ValueError("No key at this frame.")
        if kind == "moveKey":
            to = edit["to"]
            if any(remember(to)):
                raise ValueError("Destination already contains a key on this channel.")
            return before, {}, (frame, to)
        if kind == "interpolation":
            mode = edit["value"]
            if mode not in ("BEZIER", "LINEAR", "CONSTANT"):
                raise ValueError("Use BEZIER, LINEAR or CONSTANT interpolation.")
            keys[frame] = [dict(interpolation=mode) if key else None for key in source]
        else:
            keys[frame] = [None] * count
    return before, keys, None


def change_keys(obj, target, attr, edit):
    selected = tracks(obj, target, attr)
    before, keys, move = key_plan(target, attr, edit, selected)
    # Inserting even a single key can move handles on neighboring keys.
    # Cap packed handle history at 512 KiB per edit (32 MiB total).
    if sum(len(fc.keyframe_points) for fc in selected.values()) > 32768:
        raise ValueError("Too many keys on this channel for reversible editing.")
    handles = {}
    for i, fc in selected.items():
        handles[i] = {}
        if fc.keyframe_points:
            for field in ("handle_left", "handle_right"):
                xy = array("f", [0]) * (2 * len(fc.keyframe_points))
                fc.keyframe_points.foreach_get(field, xy)
                handles[i][field] = xy
    raw = tuple(getattr(target, attr))
    had_data = obj.animation_data is not None
    had_action = had_data and obj.animation_data.action is not None
    try:
        write_keys(obj, target, attr, keys, move=move)
        after = key_guard(obj, target, attr)
    except Exception:
        write_keys(obj, target, attr, before, handles)
        setattr(target, attr, raw)
        if not had_action:
            release_empty_action(obj, (obj.animation_data.action.name, had_data))
        raise
    created = None if had_action else (obj.animation_data.action.name, had_data)
    return (before, handles, raw, created), after


def apply(cmd, check_grant):
    obj = resolve(cmd)
    edit = cmd["edit"]
    if cmd.get("stamp") != stamp(obj):
        raise ValueError("Object changed. Inspect the current transform and keys before editing.")
    check_grant(cmd)
    entry = dict(id=cmd["id"], actor=cmd["actor"], name=obj.name, uid=obj.session_uid, edit=edit)
    if edit["kind"] == "modifier":
        history.append((entry, "modifier", None, modifiers.add(obj, edit)))
        return entry
    target, attr = editable_channel(obj, edit)
    if attr in surface_channels:
        value = edit["value"]
        if type(value) not in (float, int) or not 0 <= value <= 1:
            raise ValueError("Expected a material value from zero to one.")
        before = read_surface(obj, attr)
        write_surface(obj, attr, value, value)
        after = read_surface(obj, attr)
    elif attr == "color":
        code = edit["value"]
        if not isinstance(code, str) or not re.fullmatch("#[0-9a-fA-F]{6}", code):
            raise ValueError("Expected a hex color.")
        rgb = Color(tuple(n / 255 for n in bytes.fromhex(code[1:]))).from_srgb_to_scene_linear()
        before = colors(obj)
        uid, diffuse, socket = before
        set_colors(obj, (uid, (*rgb, diffuse[3]), (*rgb, socket[3]) if socket else None))
        after = colors(obj)
    elif edit["kind"] in key_edits:
        before, after = change_keys(obj, target, attr, edit)
    else:
        if any(fc.data_path == target.path_from_id(attr) for fc in curves(obj)):
            raise ValueError("This channel is animated. Edit its keys instead.")
        before = tuple(getattr(target, attr))
        setattr(target, attr, components(target, edit["kind"], edit["value"]))
        after = tuple(getattr(target, attr))
    history.append((entry, attr, before, after))
    return entry


def undo(cmd):
    for entry, saved_attr, before, after in reversed(history):
        if entry["id"] == cmd["changeId"] and not entry.get("undone"):
            break
    else:
        raise ValueError("Change expired or already undone.")
    obj = resolve(entry)
    edit = entry["edit"]
    if saved_attr == "modifier":
        modifiers.undo(obj, after)
        entry["undone"] = True
        return entry
    target, attr = editable_channel(obj, edit)
    conflict = ValueError("This channel changed after the edit. Undo would overwrite newer work.")
    if saved_attr != attr:
        raise conflict
    if attr in surface_channels:
        if read_surface(obj, attr) != after:
            raise conflict
        write_surface(obj, attr, before[1], before[2])
    elif attr == "color":
        if colors(obj) != after:
            raise conflict
        set_colors(obj, before)
    elif edit["kind"] in key_edits:
        if key_guard(obj, target, attr) != after:
            raise conflict
        keys, handles, raw, created = before
        write_keys(obj, target, attr, keys, handles)
        selected = tracks(obj, target, attr)
        value = getattr(target, attr)
        for i, n in enumerate(raw):
            if i not in selected or not selected[i].keyframe_points:
                value[i] = n
        release_empty_action(obj, created)
    else:
        if (tuple(getattr(target, attr)) != after or
                any(fc.data_path == target.path_from_id(attr) for fc in curves(obj))):
            raise conflict
        setattr(target, attr, before)
    entry["undone"] = True
    return entry
