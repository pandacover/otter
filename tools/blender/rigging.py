"""Studio rig actions. Commands resolve only visible layer objects by name."""
import hashlib
import math
from array import array

import bpy
from mathutils import Euler, Matrix, Vector
from mathutils.bvhtree import BVHTree

IK = "Zero IK"
PLANT = "Zero Foot Plant"
GRIP = "_zero_grip"
OWNED = {IK: "_zero_ik", PLANT: "_zero_foot_plant"}
AXES = ("+X", "-X", "+Y", "-Y", "+Z", "-Z")


def require(test, reason):
    if not test:
        raise ValueError(reason)


def number(value, limit):
    require(type(value) in (int, float) and math.isfinite(value) and abs(value) <= limit,
            "Check the control value.")
    return value


def vector(params, key, limit):
    xyz = params.get(key, [0, 0, 0])
    require(isinstance(xyz, list) and len(xyz) == 3, "Enter three coordinates.")
    return Vector([number(v, limit) for v in xyz])


def rows(mat):
    return tuple(tuple(row) for row in mat)


def target_for(obj, name, local_bone=None):
    if obj.type == "ARMATURE" and local_bone and (not name or name == obj.name):
        return obj
    if not name:
        return None
    matches = [t for t in bpy.context.view_layer.objects if t.name == name]
    require(len(matches) == 1 and matches[0] != obj, "Select one distinct target.")
    return matches[0]


def bones(obj):
    return [b.name for b in obj.pose.bones][:4096] if obj and obj.type == "ARMATURE" else []


def volume_modifiers(obj):
    return [m for m in obj.modifiers if m.type == "ARMATURE" and m.object]


def contact_mesh(obj, digest):
    evaluated = obj.evaluated_get(bpy.context.evaluated_depsgraph_get())
    mesh = evaluated.data
    require(0 < len(mesh.vertices) <= 80000 and 0 < len(mesh.loop_triangles) <= 120000,
            "Choose meshes with up to 80,000 vertices and 120,000 triangles each.")
    # Read each vertex once. Fingerprint evaluated positions and tessellation
    # so a manual deformation, action or modifier invalidates a pending fix.
    world = evaluated.matrix_world
    points = [world @ v.co for v in mesh.vertices]
    faces = [tuple(t.vertices) for t in mesh.loop_triangles]
    digest.update(array("f", (n for p in points for n in p)))
    digest.update(array("I", (n for face in faces for n in face)))
    bounds = [(min(axis), max(axis)) for axis in zip(*points)]
    return bounds, points, faces


def contact(obj, target, digest):
    a, pa, fa = contact_mesh(obj, digest)
    b, pb, fb = contact_mesh(target, digest)
    distances = {}
    for i, (low, high) in enumerate(a):
        distances[AXES[2*i]] = b[i][1] - low
        distances[AXES[2*i+1]] = high - b[i][0]
    overlap = min(distances.values()) >= 0
    # BVH overlap returns every pair. Bound worst-case pair counts by
    # requiring smaller meshes for exact surface checks.
    hits = 0
    if overlap:
        hits = None
        if len(fa) * len(fb) <= 2_000_000:
            left = BVHTree.FromPolygons(pa, fa, all_triangles=True)
            right = BVHTree.FromPolygons(pb, fb, all_triangles=True)
            hits = len(left.overlap(right))
    return dict(boundsOverlap=overlap, distances=distances, intersections=hits)


def influence_curve(obj, control):
    data = obj.animation_data
    if not data or not data.action:
        return None
    action = data.action
    require(len(action.layers) == 1 and len(action.layers[0].strips) == 1 and data.action_slot,
            "Choose a single-layer active action.")
    bag = action.layers[0].strips[0].channelbag(data.action_slot)
    return bag.fcurves.find(control.path_from_id("influence")) if bag else None


def key_values(curve):
    return [tuple(k.co) for k in curve.keyframe_points] if curve else []


def inspect(obj, params):
    require(obj.type in ("ARMATURE", "MESH"), "Select a rig or mesh.")
    target = target_for(obj, params.get("target"), params.get("targetBone"))
    pole = target_for(obj, params.get("pole"), params.get("poleBone"))
    digest = hashlib.sha256()
    report = dict(bones=bones(obj), targetBones=bones(target))
    state = [bpy.context.scene.frame_current_final, params.get("bone")]
    if obj.type == "ARMATURE":
        report["actions"] = {
            "ik": "bone, target, optional targetBone, pole, poleBone, poleAngle (degrees), chain, "
                  "strength, useTail, stretch. Omit a bone target's object for this rig.",
            "fk": "bone to disable Studio IK",
            "plant": "bone, chain, start, end including current frame",
        }
        report["poseTool"] = "Use curves action pose with bone, channel, value and optional frame."
        if pole and pole.type == "ARMATURE":
            report["poleBones"] = bones(pole)
        for item, field in ((target, "targetBone"), (pole, "poleBone")):
            name = params.get(field)
            if name:
                require(item and item.pose and name in item.pose.bones, "Choose an existing IK target bone.")
                state.append((field, name, item.session_uid, rows(item.pose.bones[name].matrix)))
    else:
        report["actions"] = ["grip", "release", "volume", "separate"]
    for item in (obj, target, pole):
        if not item:
            continue
        state.append((item.session_uid, item.name, rows(item.matrix_world),
                      item.parent and item.parent.session_uid, item.parent_bone))
        if item.type == "ARMATURE" and params.get("bone"):
            bone = item.pose.bones.get(params["bone"])
            if bone:
                state.append((bone.name, rows(bone.matrix), tuple(bone.tail),
                              [(parent.name, rows(parent.matrix)) for parent in bone.parent_recursive[:7]]))
    if obj.type == "ARMATURE":
        bone = obj.pose.bones.get(params.get("bone", ""))
        if bone:
            report["head"] = list(obj.matrix_world @ bone.head)
            report["tip"] = list(obj.matrix_world @ bone.tail)
            report["maxChain"] = min(8, len(bone.parent_recursive)+1)
            controls = []
            for c in bone.constraints:
                if c.type == "IK":
                    controls.append(dict(name=c.name, target=c.target.name if c.target else "",
                                         chain=c.chain_count, strength=c.influence, muted=c.mute,
                                         targetBone=c.subtarget, pole=c.pole_target.name if c.pole_target else "",
                                         poleBone=c.pole_subtarget, poleAngle=math.degrees(c.pole_angle),
                                         useTail=c.use_tail, stretch=c.use_stretch))
                    for item, name in ((c.target, c.subtarget), (c.pole_target, c.pole_subtarget)):
                        if item:
                            sub = item.pose and item.pose.bones.get(name)
                            state.append((item.session_uid, rows(item.matrix_world),
                                          rows(sub.matrix) if sub else None))
                    if c.name == PLANT and bone.get(OWNED[PLANT]):
                        state.append(key_values(influence_curve(obj, c)))
            report["controls"] = controls
    else:
        modifiers = volume_modifiers(obj)
        if len(modifiers) == 1:
            report["preserved"] = modifiers[0].use_deform_preserve_volume
            state.append((modifiers[0].name, modifiers[0].object.session_uid))
        report["gripped"] = obj.get(GRIP) == 1
        if target and target.type == "MESH":
            report["contact"] = contact(obj, target, digest)
    digest.update(repr((state, report)).encode())
    report["token"] = digest.hexdigest()
    return report


def independent(obj, target):
    stack, seen = [target], set()
    while stack:
        item = stack.pop()
        if item in seen:
            continue
        seen.add(item)
        require(item != obj, "The target depends on this object.")
        if item.parent:
            stack.append(item.parent)
        stack.extend(c.target for c in item.constraints if getattr(c, "target", None))
        stack.extend(m.object for m in item.modifiers if getattr(m, "object", None))


def replace_points(curve, values):
    curve.keyframe_points.clear()
    curve.keyframe_points.add(len(values))
    for point, (frame, strength) in zip(curve.keyframe_points, values):
        point.co = frame, strength
        point.interpolation = 'CONSTANT'
    curve.update()


def key_plant(obj, control, start, end):
    data = obj.animation_data
    action = data.action if data else None
    require(not data or (not data.nla_tracks and not data.drivers and
                        (not action or (action.users == 1 and action.is_editable))),
            "Planting needs a single-user action without NLA or drivers.")
    curve = influence_curve(obj, control)
    prior = key_values(curve)
    if curve:
        require(not curve.lock and not curve.mute and not curve.modifiers and
                len(prior) == 4 and [v for _, v in prior] == [0, 1, 1, 0] and
                all(k.interpolation == 'CONSTANT' for k in curve.keyframe_points),
                "The original foot plant curve has been customized. Edit it in Blender.")
    previous = control.influence
    try:
        if not curve:
            require(control.keyframe_insert(data_path="influence", frame=start),
                    "Could not create the plant channel.")
            curve = influence_curve(obj, control)
        replace_points(curve, [(start-1, 0), (start, 1), (end, 1), (end+1, 0)])
        control.influence = 1
        obj.update_tag()
        bpy.context.view_layer.update()
        require(control.is_valid, "Blender rejected this foot plant.")
    except Exception:
        if curve and prior:
            replace_points(curve, prior)
        elif curve:
            ad = obj.animation_data
            ad.action.layers[0].strips[0].channelbag(ad.action_slot).fcurves.remove(curve)
        if not action and obj.animation_data and obj.animation_data.action:
            created = obj.animation_data.action
            obj.animation_data.action = None
            if not created.users:
                bpy.data.actions.remove(created)
            if not data:
                obj.animation_data_clear()
        control.influence = previous
        raise


def check_ik_target(obj, target, subtarget, chain):
    require(target and target.visible_get() and target.type in ("EMPTY", "MESH", "CAMERA", "LIGHT", "ARMATURE"),
            "Choose a visible IK target.")
    if target != obj:
        independent(obj, target)
    if target.type == "ARMATURE":
        control = target.pose.bones.get(subtarget)
        require(control, "Choose an IK target bone.")
        # An independent helper bone is common on a single character rig.
        # Never drive the chain from itself, a descendant or another solver.
        for part in [control, *control.parent_recursive]:
            require((target != obj or part not in chain) and not any(not c.mute for c in part.constraints),
                    "Choose an independent control bone outside the solved chain.")
    else:
        require(not subtarget, "A bone target needs an armature.")


def rig(obj, p, target):
    bone = obj.pose.bones.get(p.get("bone", ""))
    require(bone and obj.data.pose_position == 'POSE', "Select a pose bone.")
    controls = [c for c in bone.constraints if c.name in (IK, PLANT)]
    require(all(c.type == "IK" and bone.get(OWNED[c.name]) == 1 for c in controls),
            "A Studio control name is already used by another constraint.")
    if p["action"] == "fk":
        require(controls, "No Studio IK on that bone.")
        for c in controls:
            c.mute = True
        return

    chain = p.get("chain", min(2, len(bone.parent_recursive)+1))
    require(type(chain) is int and 1 <= chain <= min(8, len(bone.parent_recursive)+1),
            "Choose a chain no longer than this bone and its parents (up to eight).")
    planting = p["action"] == "plant"
    if planting:
        scene = bpy.context.scene
        start, end = p.get("start", scene.frame_current), p.get("end", scene.frame_end)
        require(type(start) is int and type(end) is int and
                scene.frame_start <= start <= scene.frame_current <= end <= scene.frame_end
                and 1 <= end-start < 3600, "Include the current frame in a range of 2 to 3,600 frames.")
    else:
        pole = target_for(obj, p.get("pole"), p.get("poleBone"))
        subtarget, pole_bone = p.get("targetBone", ""), p.get("poleBone", "")
        tail, stretch = p.get("useTail", True), p.get("stretch", False)
        require(type(tail) is bool and type(stretch) is bool, "Use boolean useTail and stretch.")
        solved = [bone, *bone.parent_recursive[:chain-1]]
        check_ik_target(obj, target, subtarget, solved)
        angle = number(p.get("poleAngle", 0), 180)
        if pole:
            require((pole, pole_bone) != (target, subtarget), "Choose a different pole target.")
            check_ik_target(obj, pole, pole_bone, solved)
        else:
            require(not angle, "Choose a pole target before setting the pole angle.")
    strength = number(p.get("strength", 1), 1)
    require(strength >= 0, "Strength must be between 0 and 1.")
    name = PLANT if planting else IK
    control = bone.constraints.get(name)
    fields = ("target", "subtarget", "pole_target", "pole_subtarget", "pole_angle", "chain_count",
              "influence", "use_tail", "use_stretch", "mute")
    old = [(c, {key: getattr(c, key) for key in fields}) for c in controls]
    added = control is None
    anchor = previous_tip = None
    try:
        if planting:
            target = control.target if control else None
            if target:
                require(target.type == 'EMPTY' and target.get("_zero_plant") == 1 and
                        not target.parent and not target.constraints and not target.animation_data,
                        "The plant anchor has been customized. Edit it in Blender.")
                previous_tip = target.location.copy()
            else:
                target = anchor = bpy.data.objects.new("Plant · " + bone.name, None)
                anchor["_zero_plant"] = 1
                anchor.empty_display_size = .08
                bpy.context.scene.collection.objects.link(anchor)
            target.location = obj.matrix_world @ bone.tail
        for c in controls:
            c.mute = True
        if added:
            control = bone.constraints.new("IK")
            control.name = name
            bone[OWNED[name]] = 1
        control.target = target
        control.chain_count = chain
        control.use_tail = True
        control.use_stretch = False
        control.mute = False
        if planting:
            key_plant(obj, control, start, end)
        else:
            control.subtarget = subtarget
            control.pole_target = pole
            control.pole_subtarget = pole_bone
            control.pole_angle = math.radians(angle)
            control.use_tail, control.use_stretch = tail, stretch
            control.influence = strength
            bpy.context.view_layer.update()
            require(control.is_valid, "Blender rejected this IK target.")
    except Exception:
        if added and control:
            bone.constraints.remove(control)
            if OWNED[name] in bone:
                del bone[OWNED[name]]
        if anchor:
            bpy.data.objects.remove(anchor, do_unlink=True)
        elif previous_tip is not None:
            target.location = previous_tip
        for c, values in old:
            for key, value in values.items():
                setattr(c, key, value)
        bpy.context.view_layer.update()
        raise


def move_mesh(obj, p, target, report):
    action = p["action"]
    require(not obj.constraints and not obj.animation_data and
            not any((*obj.lock_location, *obj.lock_rotation, *obj.lock_scale))
            and tuple(obj.delta_location) == (0, 0, 0) and tuple(obj.delta_scale) == (1, 1, 1)
            and tuple(obj.delta_rotation_euler) == (0, 0, 0)
            and tuple(obj.delta_rotation_quaternion) == (1, 0, 0, 0),
            "Use an unlocked, unanimated mesh without constraints or delta transforms.")
    parent = obj.parent
    parent_type, parent_bone = obj.parent_type, obj.parent_bone
    inverse, original = obj.matrix_parent_inverse.copy(), obj.matrix_basis.copy()
    world = obj.matrix_world.copy()
    marker = obj.get(GRIP)
    held = marker == 1 and parent and parent_type == "BONE"
    require(not parent or held, "This mesh already has a parent. Detach it in Blender first.")
    if action == "grip":
        require(target and target.type == "ARMATURE" and p.get("bone", "") in target.pose.bones,
                "Select an armature and a hand bone.")
        independent(obj, target)
        offset = vector(p, "offset", 1000)
        angles = Euler(tuple(map(math.radians, vector(p, "rotation", 3600))))
        local = Matrix.LocRotScale(offset, angles, obj.scale.copy())
    elif action == "release":
        require(held, "Select a Studio-gripped prop.")
    else:
        require(not parent and target and target.type == "MESH", "Choose two independent meshes.")
        independent(obj, target)
        contact_info = report["contact"]
        require(contact_info["boundsOverlap"], "The mesh bounds no longer overlap.")
        distances = contact_info["distances"]
        axis = p.get("axis", "auto")
        if axis == "auto":
            axis = min(distances, key=distances.get)
        require(axis in AXES, "Select a world axis.")
        gap = number(p.get("gap", 0.001), 1)
        require(gap >= 0, "Clearance must be positive.")
        displacement = Vector((0, 0, 0))
        displacement[AXES.index(axis)//2] = (distances[axis] + max(gap, 1e-5)) * (1 if axis[0] == "+" else -1)
    try:
        if action == "grip":
            obj.parent = target
            obj.parent_type = "BONE"
            obj.parent_bone = p["bone"]
            obj.matrix_parent_inverse = Matrix.Identity(4)
            obj.matrix_basis = local
            obj[GRIP] = 1
        elif action == "release":
            obj.parent = None
            obj.matrix_world = world
            del obj[GRIP]
        else:
            obj.location += displacement
        bpy.context.view_layer.update()
        if action == "separate":
            result = contact(obj, target, hashlib.sha256())
            require(not result["boundsOverlap"], "Could not safely separate the evaluated meshes.")
        elif action == "release":
            require(all(abs(x-y) < 1e-4 for a, b in zip(world, obj.matrix_world) for x, y in zip(a, b)),
                    "Shear prevents an in-place release. Detach the prop in Blender.")
    except Exception:
        obj.parent = parent
        obj.parent_type = parent_type
        obj.parent_bone = parent_bone
        obj.matrix_parent_inverse = inverse
        obj.matrix_basis = original
        if marker is not None:
            obj[GRIP] = marker
        elif GRIP in obj:
            del obj[GRIP]
        bpy.context.view_layer.update()
        raise


def apply(obj, params):
    require(obj.is_editable and not obj.library and not obj.override_library,
            "Use a local editable object.")
    report = inspect(obj, params)
    require(params.get("token") == report["token"], "Rig or target changed. Inspect again.")
    target = target_for(obj, params.get("target"), params.get("targetBone"))
    action = params.get("action")
    if action in ("ik", "fk", "plant") and obj.type == "ARMATURE":
        rig(obj, params, target)
    elif action == "volume" and obj.type == "MESH":
        require("preserved" in report and type(params.get("preserved")) is bool,
                "Select a mesh with one armature modifier.")
        volume_modifiers(obj)[0].use_deform_preserve_volume = params["preserved"]
    elif action in ("grip", "release", "separate") and obj.type == "MESH":
        move_mesh(obj, params, target, report)
    else:
        raise ValueError("Choose a supported action for this object.")
