"""Bake a session-local body track to an isolated FK rotation layer."""
import hashlib
import json
import math
import re

import bpy
from mathutils import Quaternion, Vector

folder = ticket = None  # Supplied by the Blender session.
# Each segment runs from a proximal landmark to a distal landmark in extract.py.
SEGMENTS = {
    "upperArm": (0, ("upperarm", "arm")),
    "forearm": (2, ("forearm", "lowerarm")),
    "thigh": (6, ("thigh", "upleg", "upperleg")),
    "shin": (8, ("shin", "leg", "lowerleg")),
    "foot": (10, ("foot",)),
}
ROLES = {f"{part}.{side}": base + offset for part, (base, _) in SEGMENTS.items()
         for offset, side in enumerate("LR")}


def suggest(names):
    aliases = {}
    for name in names:
        key = re.sub("[^a-z0-9]", "", name.lower())
        key = re.sub(r"^(mixamorig[0-9]*|jbip|def)", "", key)
        aliases.setdefault(key, []).append(name)
    mapping = {}
    for role in ROLES:
        part, side = role.split(".")
        hits = [name for word in SEGMENTS[part][1]
                for label in (side.lower(), "left" if side == "L" else "right")
                for key in (label + word, word + label) for name in aliases.get(key, [])]
        if len(hits) == 1:
            mapping[role] = hits[0]
    return mapping


def load(obj, preview):
    if obj.type != "ARMATURE" or not obj.pose or len(obj.pose.bones) > 512:
        raise ValueError("Choose a character armature with up to 512 bones.")
    scene = bpy.context.scene
    fps = scene.render.fps / scene.render.fps_base
    data = obj.animation_data
    reason = ""
    if not obj.is_editable or obj.library or obj.override_library:
        reason = "Choose a local editable armature."
    elif data and data.action:
        reason = "Move the active action to a layer in Motion first."
    elif data and (data.use_tweak_mode or not data.use_nla or data.drivers
                   or any(t.is_solo for t in data.nla_tracks) or len(data.nla_tracks) >= 32):
        reason = "Use an enabled NLA stack under 32 layers without drivers, solo or tweak mode."
    digest = hashlib.sha256()

    def mark(*values):
        digest.update(repr(values).encode())

    mark(obj.session_uid, reason, fps, scene.frame_start, scene.frame_end,
         [tuple(row) for row in obj.matrix_world])
    if data:
        for track in data.nla_tracks:
            mark(track.name, track.mute, track.lock,
                 [(s.action and s.action.session_uid, s.frame_start, s.frame_end, s.mute)
                  for s in track.strips])
    bones = []
    for bone in obj.pose.bones:
        mark(bone.name, bone.parent and bone.parent.name, bone.rotation_mode,
             bone.bone.use_inherit_rotation, [tuple(row) for row in bone.bone.matrix_local],
             tuple(bone.lock_rotation), bone.lock_rotation_w, len(bone.constraints))
        if not (any(bone.lock_rotation) or bone.lock_rotation_w or bone.constraints
                or bone.rotation_mode == "AXIS_ANGLE"):
            bones.append(bone.name)

    path = folder / "capture.json"
    clip, poses = None, []
    if path.is_file() and path.stat().st_size <= 1_048_576:
        raw = path.read_bytes()
        doc = json.loads(raw)
        if doc.get("ticket") == ticket:
            digest.update(raw)
            poses = doc["poses"]
            span = (poses[-1][0] - poses[0][0]) * fps / 1000
            clip = dict(count=len(poses), sampled=doc["sampled"], frames=math.ceil(span) + 1)
            if preview:
                # Compact frontal projection for scrubbing, without the source frames.
                clip["preview"] = [[[round(100*x), round(-100*z), v >= .35] for x, _, z, v in points]
                                   for _, points in poses[::math.ceil(len(poses)/32)]]
    return dict(bones=bones, roles=list(ROLES), mapping=suggest(bones), clip=clip,
                reason=reason, token=digest.hexdigest()), poses, fps


def inspect(obj, params):
    return load(obj, params.get("preview") is True)[0]


def rotations(obj, mapping, poses, fps, start, heading, smoothing):
    # Solve in the rig's rest space. Include intermediates so bone rolls and
    # rotations from a mapped parent propagate to each child exactly once.
    targets = {name: ROLES[role] for role, name in mapping.items()}
    chain = {}
    for name in targets:
        b = obj.pose.bones[name]
        while b and b.name not in chain:
            chain[b.name] = b
            b = b.parent if b.bone.use_inherit_rotation else None
    rest = {name: b.bone.matrix_local.to_quaternion() for name, b in chain.items()}
    order = sorted(chain.values(), key=lambda b: len(b.parent_recursive))
    transform = obj.matrix_world.to_3x3().inverted() @ Quaternion((0, 0, 1), math.radians(heading)).to_matrix()
    previous, filtered, keys = {}, {}, {name: [] for name in targets}
    for ms, points in poses:
        frame = start + (ms - poses[0][0]) * fps / 1000
        basis = {}
        for b in order:
            name = b.name
            base = rest[name]
            if b.parent and b.bone.use_inherit_rotation:
                parent = b.parent.name
                base = basis[parent] @ rest[parent].inverted() @ base
            basis[name] = base
            if name not in targets:
                continue
            i = targets[name]
            a, z = points[i], points[i+2]
            direction = transform @ (Vector(z[:3]) - Vector(a[:3]))
            if min(a[3], z[3]) < .35 or direction.length < .001:
                if name in previous:
                    basis[name] = base @ previous[name]
                continue
            direction.normalize()
            if name in filtered:
                direction = direction.lerp(filtered[name], smoothing).normalized()
            filtered[name] = direction
            q = Vector((0, 1, 0)).rotation_difference(base.inverted() @ direction)
            if name in previous and previous[name].dot(q) < 0:
                q.negate()
            previous[name] = q
            basis[name] = base @ q
            values = keys[name]
            if b.rotation_mode == "QUATERNION":
                rotation = q
            elif values:
                rotation = q.to_euler(b.rotation_mode, values[-1][1])
            else:
                rotation = q.to_euler(b.rotation_mode)
            values.append((frame, rotation))
    for name, values in keys.items():
        if len(values) < 2:
            raise ValueError(f"Too few visible samples for {name}. Skip that bone or choose another clip.")
    return keys


def bake(obj, keys, start):
    fresh = obj.animation_data is None
    action = bpy.data.actions.new("Video capture")
    track = None
    try:
        slot = action.slots.new("OBJECT", obj.name)
        strip = action.layers.new(action.name).strips.new(type="KEYFRAME")
        bag = strip.channelbag(slot, ensure=True)
        first = min(values[0][0] for values in keys.values())
        for name, values in keys.items():
            bone = obj.pose.bones[name]
            prop = "rotation_quaternion" if bone.rotation_mode == "QUATERNION" else "rotation_euler"
            for i in range(len(values[0][1])):
                fc = bag.fcurves.new(bone.path_from_id(prop), index=i)
                fc.keyframe_points.add(len(values))
                fc.keyframe_points.foreach_set("co", [n for t, r in values for n in (t, r[i])])
                for key in fc.keyframe_points:
                    key.interpolation = "LINEAR"
                fc.update()
        tracks = obj.animation_data_create().nla_tracks
        track = tracks.new(prev=tracks[-1]) if tracks else tracks.new()
        track.name = action.name
        layer = track.strips.new(action.name, start, action)
        layer.action_slot = slot
        layer.frame_start = first
        layer.extrapolation = "NOTHING"
        layer.blend_type = "REPLACE"
    except Exception:
        if track:
            tracks.remove(track)
        if fresh:
            obj.animation_data_clear()
        bpy.data.actions.remove(action)
        raise


def apply(obj, params):
    report, poses, fps = load(obj, False)
    if params.get("action") != "retarget" or params.get("token") != report["token"]:
        raise ValueError("The rig or pose track changed. Inspect Capture again.")
    if report["reason"] or not poses:
        raise ValueError(report["reason"] or "Select a reference video first.")
    mapping = params.get("mapping", report["mapping"])
    if (not isinstance(mapping, dict) or not mapping
            or any(k not in ROLES or v not in report["bones"] for k, v in mapping.items())
            or len(set(mapping.values())) != len(mapping)):
        raise ValueError("Map each segment to a distinct unlocked FK bone.")
    start = params.get("start")
    scene = bpy.context.scene
    if (type(start) is not int or start < scene.frame_start
            or start + report["clip"]["frames"] - 1 > scene.frame_end):
        raise ValueError("Fit the capture within the scene range.")
    heading, smoothing = params.get("heading", 0), params.get("smoothing", .35)
    if not (type(heading) in (int, float) and abs(heading) <= 180
            and type(smoothing) in (int, float) and 0 <= smoothing <= .9):
        raise ValueError("Use heading ±180 degrees and smoothing from 0 to 0.9.")
    keys = rotations(obj, mapping, poses, fps, start, heading, smoothing)
    bake(obj, keys, start)
