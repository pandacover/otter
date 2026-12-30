"""Bake evaluated source bone motion in the destination rest basis."""
import hashlib
import re
import bpy

capture = None


def canonical(name):
    label = re.sub("[^a-z0-9]", "", name.lower())
    return re.sub("^(mixamorig[0-9]*|jbip|def)", "", label)


def inspect(obj, p):
    if obj.type != "ARMATURE":
        raise ValueError("Select the destination armature.")
    rigs = [o for o in bpy.context.view_layer.objects if o.type == "ARMATURE" and o != obj]
    source = next((o for o in rigs if o.name == p.get("source")), None)
    if not source and not p.get("source") and len(rigs) == 1:
        source = rigs[0]
    if not source:
        return dict(sources=[o.name for o in rigs], actions="Study with source set to a second armature.")
    report = capture.inspect(obj, {})
    names = source.pose.bones.keys()
    targets = {canonical(b):b for b in report["bones"]}
    mapping = {name:targets[canonical(name)] for name in names if canonical(name) in targets}
    for role, name in capture.suggest(names).items():
        if role in report["mapping"]:
            mapping[name] = report["mapping"][role]
    token = hashlib.sha256(repr((report["token"], source.session_uid, names,
                                  source.data.session_uid, mapping)).encode()).hexdigest()
    return dict(token=token, source=source.name, mapping=mapping, reason=report["reason"],
                unmatched=[n for n in names if n not in mapping], targets=report["bones"],
                actions="retarget with source rig, optional mapping from source to target bone, start/end, step and destination. Bakes FK rotations to a new NLA track.")


def apply(obj, p):
    info = inspect(obj, p)
    if p.get("action") != "retarget" or not info.get("token") or p.get("token") != info["token"]:
        raise ValueError("Study the source and destination rigs again.")
    if info["reason"]:
        raise ValueError(info["reason"])
    source = bpy.context.view_layer.objects[info["source"]]
    mapping = p.get("mapping", info["mapping"])
    if not mapping or not set(mapping.values()).issubset(info["targets"]) or len(set(mapping.values())) != len(mapping):
        raise ValueError("Map source bones to distinct unlocked destination bones.")
    scene = bpy.context.scene
    start, end = p.get("start", scene.frame_start), p.get("end", scene.frame_end)
    step, destination = p.get("step", 1), p.get("destination", start)
    if not scene.frame_start <= start < end <= scene.frame_end or step < 1:
        raise ValueError("Choose a positive step within the source animation range.")
    original = scene.frame_current, scene.frame_subframe
    keys = {name:[] for name in mapping.values()}
    try:
        graph = bpy.context.evaluated_depsgraph_get()
        for frame in [*range(start, end, step), end]:
            scene.frame_set(frame)
            evaluated = source.evaluated_get(graph)
            for name, target in mapping.items():
                bone, dst = evaluated.pose.bones[name], obj.pose.bones[target]
                # Convert evaluated parent-space deltas to world rest axes, then
                # into each target's bone basis. This preserves differences in roll.
                rotation = bone.matrix.to_quaternion()
                if bone.parent and bone.bone.use_inherit_rotation:
                    rotation = (bone.parent.bone.matrix_local.to_quaternion() @
                                bone.parent.matrix.to_quaternion().inverted() @ rotation)
                delta = rotation @ bone.bone.matrix_local.to_quaternion().inverted()
                axes = (evaluated.matrix_world.to_quaternion().inverted() @
                        obj.matrix_world.to_quaternion() @ dst.bone.matrix_local.to_quaternion())
                q = axes.inverted() @ delta @ axes
                previous = keys[target]
                if dst.rotation_mode != "QUATERNION":
                    q = q.to_euler(dst.rotation_mode, previous[-1][1]) if previous else q.to_euler(dst.rotation_mode)
                elif previous and q.dot(previous[-1][1]) < 0:
                    q.negate()
                previous.append((destination+frame-start, q))
    finally:
        scene.frame_set(original[0], subframe=original[1])
    capture.bake(obj, keys, destination)
    track = obj.animation_data.nla_tracks[-1]
    track.name = track.strips[0].action.name = "Retarget - " + source.name
