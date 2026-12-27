"""Animation layers backed by Blender's native non-linear animation stack."""
import hashlib

import bpy

edits = None  # Bundled edits helper injected by the session loader.
BLENDS = ("REPLACE", "ADD", "COMBINE")
LIMIT = 32


def curves(owner):
    action = owner.action
    if not action or not action.layers or not action.layers[0].strips or not owner.action_slot:
        return ()
    bag = action.layers[0].strips[0].channelbag(owner.action_slot)
    return bag.fcurves if bag else ()


def simple(track):
    # Never flatten transitions, complex timing or animated envelopes.
    if track.lock or len(track.strips) != 1:
        return None
    strip = track.strips[0]
    if (strip.type != "CLIP" or not strip.action or not strip.action_slot
            or strip.blend_type not in BLENDS or strip.mute or strip.use_animated_time
            or strip.use_auto_blend or strip.blend_in or strip.blend_out or strip.modifiers
            or strip.repeat != 1 or strip.scale != 1 or strip.use_reverse):
        return None
    if strip.fcurves:
        fc = strip.fcurves[0]
        if (len(strip.fcurves) != 1 or fc.data_path != "influence" or fc.lock or fc.mute
                or fc.modifiers or len(fc.keyframe_points) != 1):
            return None
    return strip


def weight(strip):
    if not strip.use_animated_influence:
        return 1.0
    return strip.fcurves[0].keyframe_points[0].co.y if strip.fcurves else strip.influence


def inspect(obj, params):
    data = obj.animation_data
    tracks = data.nla_tracks if data else ()
    active = data and data.action
    if len(tracks) > LIMIT:
        raise ValueError("Manage stacks with over 32 layers in Blender.")
    reason = ""
    if not obj.is_editable or obj.library or obj.override_library:
        reason = "Use a local editable object."
    elif data and (data.use_tweak_mode or not data.use_nla or data.drivers or any(t.is_solo for t in tracks)):
        reason = "Finish tweaking, enable NLA and clear solo mode. Driven objects are read-only."
    digest = hashlib.blake2s(digest_size=16)

    def mark(*values):
        digest.update(repr(values).encode())

    def mark_action(owner):
        a = owner.action
        mark(a.session_uid, owner.action_slot_handle, tuple(a.frame_range), edits.fingerprint(curves(owner)))

    mark(obj.session_uid, reason)
    can_push = False
    if active:
        mark_action(data)
        mark(data.action_influence, data.action_extrapolation, data.action_blend_type)
        first, last = active.frame_range
        can_push = (float(first).is_integer() and first < last and data.action_slot is not None
                    and data.action_blend_type in BLENDS and bool(curves(data)))
    rows = []
    for i, track in enumerate(tracks):
        strip = simple(track)
        row = dict(index=i, name=track.name, mute=track.mute, editable=bool(strip))
        if strip:
            mark_action(strip)
            mark(strip.action_frame_start, strip.action_frame_end, strip.extrapolation,
                 strip.use_animated_influence, strip.use_sync_length)
            row.update(action=strip.action.name, start=strip.frame_start, end=strip.frame_end,
                       influence=weight(strip), blend=strip.blend_type,
                       duplicate=(tuple(strip.action.frame_range) ==
                                  (strip.action_frame_start, strip.action_frame_end)
                                  and float(strip.frame_start).is_integer()))
        mark(row)
        rows.append(row)
    return dict(token=digest.hexdigest(), fingerprint=digest.hexdigest(), tracks=rows, reason=reason,
                active=active.name if active else None, canPush=can_push)


def set_weight(strip, value):
    if not strip.use_animated_influence and value == 1:
        return
    # Blender ignores strip.influence unless influence animation is on.
    # Use one constant control point, so evaluation at other frames is stable.
    strip.use_animated_influence = True
    fc = strip.fcurves[0]
    fc.keyframe_points[0].co.y = value
    fc.update()
    strip.influence = value


def correction(obj, params, name):
    times = [params.get(k) for k in ("start", "peak", "end")]
    scene = bpy.context.scene
    if (not all(type(t) is int for t in times)
            or not scene.frame_start <= times[0] < times[1] < times[2] <= scene.frame_end):
        raise ValueError("Choose three increasing frames in the scene.")
    value = params.get("value")
    if (not isinstance(value, list) or len(value) != 3 or not any(value)
            or not all(type(n) in (int, float) and abs(n) <= 1e5 for n in value)):
        raise ValueError("Enter a nonzero XYZ offset.")
    bone = params.get("bone")
    target = obj if not bone else obj.pose and obj.pose.bones.get(bone)
    if not target or target.constraints:
        raise ValueError("Choose an unconstrained object or pose bone.")
    path = target.path_from_id("location")
    axes = {i for i, n in enumerate(value) if n}
    if any(target.lock_location[i] for i in axes):
        raise ValueError("The selected location channel is locked.")
    # An additive strip alone would replace a static channel's rest value with
    # Blender's default zero. Require a base action for all displaced axes.
    base = set()
    for track in obj.animation_data.nla_tracks:
        strip = simple(track)
        if strip and not track.mute and strip.blend_type == "REPLACE" and weight(strip) > 0:
            base.update(fc.array_index for fc in curves(strip)
                        if fc.data_path == path and fc.keyframe_points and not fc.mute)
    if not axes <= base:
        raise ValueError("Key these location axes on a base Replace layer first.")
    action = bpy.data.actions.new(name)
    try:
        slot = action.slots.new("OBJECT", obj.name)
        strip = action.layers.new(name).strips.new(type="KEYFRAME")
        bag = strip.channelbag(slot, ensure=True)
        for i in sorted(axes):
            fc = bag.fcurves.new(path, index=i)
            for t, y in zip(times, (0, value[i], 0)):
                fc.keyframe_points.insert(t, y).interpolation = "BEZIER"
            fc.update()
        return action, slot
    except Exception:
        bpy.data.actions.remove(action)
        raise


def apply(obj, params):
    state = inspect(obj, params)
    if state["reason"]:
        raise ValueError(state["reason"])
    if state["token"] != params.get("token", params.get("fingerprint")):
        raise ValueError("Animation layers changed. Inspect again.")
    op = params.get("action")
    data = obj.animation_data
    if not data or op not in ("push", "mix", "duplicate", "remove", "offset"):
        raise ValueError("Key an action and select a valid layer operation.")
    tracks = data.nla_tracks
    if op in ("mix", "remove", "duplicate"):
        index = params.get("index")
        if type(index) is not int or not 0 <= index < len(tracks) or not simple(tracks[index]):
            raise ValueError("Choose an unlocked layer with a single simple action.")
        track = tracks[index]
        src = track.strips[0]
        if op == "remove":
            tracks.remove(track)
            return
        if op == "mix":
            before = src.blend_type, weight(src), track.mute
            blend = params.get("blend", before[0])
            influence = params.get("influence", before[1])
            mute = params.get("mute", before[2])
            if (blend not in BLENDS or type(mute) is not bool or type(influence) not in (int, float)
                    or not 0 <= influence <= 1):
                raise ValueError("Choose a supported blend and influence between zero and one.")
            try:
                src.blend_type = blend
                track.mute = mute
                set_weight(src, influence)
            except Exception:
                src.blend_type, old, track.mute = before
                set_weight(src, old)
                raise
            return
        if not state["tracks"][index]["duplicate"]:
            raise ValueError("Duplicate trimmed or retimed layers in Blender.")
    if len(tracks) >= LIMIT:
        raise ValueError("Keep up to 32 layers per object.")
    name = params.get("name") or {"push":state["active"], "duplicate":"Layer copy", "offset":"Correction"}[op]
    if (not isinstance(name, str) or not name.strip() or len(name.encode()) > 63
            or not name.isprintable()):
        raise ValueError("Use a short layer name.")
    if op == "push":
        if not state["canPush"]:
            raise ValueError("Use a keyed active action spanning at least two frames.")
        action, slot = data.action, data.action_slot
        start = int(action.frame_range[0])
        blend, amount, extend = data.action_blend_type, data.action_influence, data.action_extrapolation
    elif op == "duplicate":
        start = int(src.frame_start)
        blend, amount, extend = src.blend_type, weight(src), src.extrapolation
        slot_index = list(src.action.slots).index(src.action_slot)
        action = src.action.copy()
        slot = action.slots[slot_index]
    else:
        if data.action:
            raise ValueError("Push the active action before adding a correction.")
        action, slot = correction(obj, params, name)
        start = params["start"]
        blend, amount, extend = "ADD", 1.0, "NOTHING"
    added = None
    try:
        added = tracks.new(prev=tracks[-1] if tracks else None)
        added.name = name
        strip = added.strips.new(name, start, action)
        strip.action_slot = slot
        strip.blend_type = blend
        strip.extrapolation = extend
        set_weight(strip, amount)
        if op == "duplicate":
            added.mute = True
        if op == "push":
            data.action = None
    except Exception:
        if added is not None:
            tracks.remove(added)
        if op != "push":
            bpy.data.actions.remove(action)
        raise
