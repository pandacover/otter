"""Studio workbench for transform keys and native Blender F-Curve handles."""
import hashlib
import math

import bpy

edits = None  # Injected by the session loader, as for layers.py.
INTERPOLATION = ("CONSTANT", "LINEAR", "BEZIER", "SINE", "QUAD", "CUBIC", "QUART",
                 "QUINT", "EXPO", "CIRC", "BACK", "BOUNCE", "ELASTIC")
HANDLES = ("AUTO", "AUTO_CLAMPED", "VECTOR", "ALIGNED", "FREE")
EASING = ("AUTO", "EASE_IN", "EASE_OUT", "EASE_IN_OUT")
ACTIONS = {
    "pose": "Set local value [x,y,z] now or key it at frame. XYZ rotation in degrees.",
    "keys": "Insert or replace points [{frame,value:[x,y,z]}]. XYZ rotation in degrees.",
    "retime": "Scale time about pivot (default first selected key) by factor, then add offset frames.",
    "adjust": "Multiply native values by factor, then add offset.",
    "smooth": "Blend interior values toward neighboring keys with strength 0..1.",
    "shape": "Set interpolation, easing and/or handleType over the selected keys.",
    "handles": "One component and frame. Absolute left and/or right [frame,nativeValue] Bezier handles.",
}


def require(test, message):
    if not test:
        raise ValueError(message)


def number(value, limit=1e6):
    require(type(value) in (int, float) and math.isfinite(value) and abs(value) <= limit,
            "Expected a finite number in range.")
    return value


def describe(point):
    return dict(frame=point.co.x, value=point.co.y, left=list(point.handle_left),
                right=list(point.handle_right), leftType=point.handle_left_type,
                rightType=point.handle_right_type, interpolation=point.interpolation, easing=point.easing)


def context(obj, params):
    bone = params.get("bone")
    channel = params.get("channel", "rotation" if bone else "location")
    require(channel in edits.channels, "Choose location, rotation or scale.")
    target = obj if not bone else obj.pose and obj.pose.bones.get(bone)
    require(target, "Choose a valid pose bone.")
    attr = edits.attribute(target, channel)
    path = target.path_from_id(attr)
    data = obj.animation_data
    action = data and data.action
    curves = [fc for fc in edits.curves(obj) if fc.data_path == path]
    reason = ""
    try:
        require(not obj.library and not obj.override_library, "Choose a local editable object.")
        require(not bone or obj.data.pose_position == "POSE", "Enable the posed armature.")
        if action:
            require(not action.library and not action.override_library and data.action_slot
                    and len(action.layers) == 1 and len(action.layers[0].strips) == 1,
                    "Select a local single-layer action with an active slot.")
        edits.editable_channel(obj, dict(kind=channel, bone=bone))
        tracks = edits.tracks(obj, target, attr)
        require(len(tracks) == len(curves) and all(0 <= i < len(getattr(target, attr)) for i in tracks),
                "This channel has ambiguous component curves.")
        require(sum(len(fc.keyframe_points) for fc in curves) <= 32768, "Choose a channel with fewer keys.")
    except ValueError as error:
        reason = str(error)
    state = (obj.session_uid, obj.name, bpy.context.scene.frame_current_final, bone, channel,
             target.rotation_mode, tuple(getattr(target, attr)), reason,
             action and (action.session_uid, data.action_slot_handle), edits.fingerprint(curves))
    token = hashlib.sha256(repr(state).encode()).hexdigest()
    return target, channel, attr, curves, reason, token


def inspect(obj, params):
    target, channel, attr, curves, reason, token = context(obj, params)
    data = obj.animation_data
    offset = params.get("offsetKeys", 0)
    require(type(offset) is int and offset >= 0, "Use a nonnegative offsetKeys.")
    result = dict(token=token, reason=reason, actions=ACTIONS, bone=params.get("bone"),
                  actionName=data.action.name if data and data.action else None,
                  channel=channel, property=attr, rotationMode=target.rotation_mode,
                  transform=edits.transform(target), curves=[], interpolation=INTERPOLATION,
                  handleTypes=HANDLES, easing=EASING,
                  selection="Keep bone and channel. Optional component (zero based), start and end inclusive. "
                            "Curves use native values (Euler radians, quaternion WXYZ).")
    for fc in sorted(curves, key=lambda item: item.array_index):
        points = fc.keyframe_points
        result["curves"].append(dict(component=fc.array_index, count=len(points),
                                     keys=[describe(k) for k in points[offset:offset+64]]))
        if len(points) > offset+64:
            result["nextOffsetKeys"] = offset+64
    return result


def plan(fc, p, pivot):
    """Prepare edits for all keys before changing any channel."""
    action = p["action"]
    keys = list(fc.keyframe_points)
    changes = []
    previous = None
    for i, key in enumerate(keys):
        frame, value = key.co
        change = {}
        if action == "handles":
            if abs(frame-number(p.get("frame"))) < 1e-5:
                require("left" in p or "right" in p, "Supply left or right handle coordinates.")
                change["interpolation"] = "BEZIER"
                for side in ("left", "right"):
                    if side not in p:
                        continue
                    xy = p[side]
                    require(isinstance(xy, list) and len(xy) == 2, "Supply a pair of handle coordinates.")
                    x, y = map(number, xy)
                    require(x <= frame if side == "left" else x >= frame, "Handle crosses its key.")
                    change["handle_"+side+"_type"] = "FREE"
                    change["handle_"+side] = (x, y)
        elif p.get("start", -math.inf) <= frame <= p.get("end", math.inf):
            if action == "shape":
                for field, options in (("interpolation", INTERPOLATION), ("easing", EASING),
                                       ("handleType", HANDLES)):
                    if field in p:
                        require(p[field] in options, f"Unsupported {field}.")
                        if field == "handleType":
                            change["handle_left_type"] = change["handle_right_type"] = p[field]
                        else:
                            change[field] = p[field]
                require(change, "Set interpolation, easing or handleType.")
            elif action == "smooth":
                strength = number(p.get("strength", .5), 1)
                require(strength > 0, "Choose a positive smoothing strength up to 1.")
                if 0 < i < len(keys)-1:
                    a, b = keys[i-1].co, keys[i+1].co
                    value += strength*(a.y+(b.y-a.y)*(frame-a.x)/(b.x-a.x)-value)
                    change["co_ui"] = (frame, value)
            else:
                factor = number(p.get("factor", 1), 1000)
                offset = number(p.get("offset", 0))
                if action == "retime":
                    require(factor > 0, "Choose a positive time factor.")
                    frame = pivot+(frame-pivot)*factor+offset
                    scene = bpy.context.scene
                    require(scene.frame_start <= frame <= scene.frame_end, "Retimed key outside scene range.")
                    # Transform handles about the same pivot to preserve timing.
                    change["co"] = (frame, value)
                    for side in ("handle_left", "handle_right"):
                        x, y = getattr(key, side)
                        change[side] = (pivot+(x-pivot)*factor+offset, y)
                else:
                    change["co"] = (frame, number(value*factor+offset))
                    for side in ("handle_left", "handle_right"):
                        x, y = getattr(key, side)
                        change[side] = (x, number(y*factor+offset))
        require(previous is None or frame-previous >= .01, "Keys would collide or change their order.")
        previous = frame
        if change:
            changes.append((key, change))
    return changes


def apply(obj, params):
    target, channel, attr, curves, reason, token = context(obj, params)
    require(params.get("token") == token, "Curve or target changed. Study it again.")
    require(not reason, reason)
    action = params.get("action")
    require(action in ACTIONS, "Choose a supported curve action.")
    if action in ("pose", "keys"):
        if action == "pose" and "frame" not in params:
            require(not curves, "This channel is animated. Supply a frame to set a key.")
            setattr(target, attr, edits.components(target, channel, params.get("value")))
            bpy.context.view_layer.update()
        else:
            points = params.get("points") if action == "keys" else [params]
            require(isinstance(points, list) and all(isinstance(pt, dict) and
                    type(pt.get("frame")) is int and "value" in pt for pt in points),
                    "Use integer scene frames and XYZ values.")
            edits.change_keys(obj, target, attr, dict(kind="keys", channel=channel, points=points))
        return

    component = params.get("component")
    if component is not None or action == "handles":
        require(type(component) is int, "Choose one component by index.")
        curves = [fc for fc in curves if fc.array_index == component]
    for field in ("start", "end", "pivot"):
        if field in params:
            number(params[field], 1048574)
    pivot = params.get("pivot")
    if pivot is None:
        pivot = min((key.co.x for fc in curves for key in fc.keyframe_points
                     if key.co.x >= params.get("start", -math.inf)), default=0)
    plans = [(fc, plan(fc, params, pivot)) for fc in curves]
    require(any(changes for _, changes in plans), "No matching editable keys.")
    # Handles of neighboring keys can change on update, even outside the range.
    fields = ("co", "interpolation", "easing", "handle_left_type", "handle_right_type",
              "handle_left", "handle_right")
    backups = [(fc, [describe(k) for k in fc.keyframe_points]) for fc, changes in plans if changes]
    try:
        for fc, changes in plans:
            if not changes:
                continue
            for key, update in changes:
                for field, value in update.items():
                    setattr(key, field, value)
            fc.update()
        obj.animation_data.action.update_tag()
        bpy.context.view_layer.update()
    except Exception:
        for fc, saved in backups:
            for k, row in zip(fc.keyframe_points, saved, strict=True):
                for field, value in zip(fields, ((row["frame"], row["value"]), row["interpolation"],
                                                 row["easing"], row["leftType"], row["rightType"],
                                                 row["left"], row["right"])):
                    setattr(k, field, value)
            fc.update()
        obj.animation_data.action.update_tag()
        bpy.context.view_layer.update()
        raise
