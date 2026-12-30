"""Blender 5.3 -b --factory-startup --disable-autoexec --python-exit-code 1 -P tools/blender/tests/motion.py"""
import json
from pathlib import Path
import runpy
import sys
import tempfile

import bpy

sys.dont_write_bytecode = True
root = Path(__file__).resolve().parents[1]
analyze = runpy.run_path(str(root / "motion.py"))["analyze"]
scene = bpy.context.scene
scene.frame_end = 5
cube = bpy.context.object
bpy.ops.mesh.primitive_cube_add(location=(3, .24, .37))
other = bpy.context.object
other.shape_key_add(name="Basis")
key = other.shape_key_add(name="Enter")
for pt in key.data:
    pt.co.x -= 2.5
for f, v in enumerate((0, 1, 1, 0, 1), 1):
    key.value = v
    key.keyframe_insert("value", frame=f)

bpy.ops.object.armature_add(enter_editmode=True)
rig = bpy.context.object
bones = rig.data.edit_bones
hips = bones[0]
hips.name = "Hips"
hips.head, hips.tail = (0, 0, 1), (0, 0, 1.15)
for name, x in (("Foot.L", -.16), ("Foot.R", .16)):
    foot = bones.new(name)
    foot.head, foot.tail = (x, 0, .06), (x, -.15, 0)
bpy.ops.object.mode_set(mode="OBJECT")
rig.scale = (2, 2, 2)
hip = rig.pose.bones["Hips"]
for f in range(1, 6):
    rig.location.x = .4 if f > 2 else 0
    rig.keyframe_insert("location", frame=f)
    hip.location.x = 1 if f > 3 else 0
    hip.keyframe_insert("location", frame=f)


def workspace():
    return (scene.frame_current, scene.frame_subframe, bpy.context.object, bpy.context.mode,
            bpy.context.selected_objects, len(bpy.data.meshes), len(bpy.data.objects), scene.camera)


def rejected(fn, text):
    try:
        fn()
    except ValueError as exc:
        assert text.lower() in str(exc).lower(), exc
    else:
        raise AssertionError("Expected rejection for " + text)


scene.frame_set(4, subframe=.5)
before = workspace()
with tempfile.TemporaryDirectory() as temp:
    folder = Path(temp)
    # Base meshes and object transforms never intersect. Only the evaluated shape key moves.
    collision = analyze(folder, dict(name=cube.name, params=dict(other=other.name)))
    assert [(i["start"], i["end"]) for i in collision["issues"]] == [(2, 3), (5, 5)], collision
    assert all(i["kind"] == "clipping" and i["other"] == other.name for i in collision["issues"])
    result = analyze(folder, dict(params=dict(clipping=False)))
    json.dumps(result, allow_nan=False)
    assert result["image"] and (folder / "view.png").read_bytes().startswith(b"\x89PNG\r\n\x1a\n")
    assert result["projection"]["scale"] > 0 and len(result["projection"]["center"]) == 3
    assert result["feet"] == ["Foot.L", "Foot.R"] and result["hips"] == "Hips"
    assert result["trajectories"][0]["points"][-1] == [2.4, 0, 2], result
    assert {(i["kind"], i["bone"], i["start"], i["end"]) for i in result["issues"]} == {
        ("footSlide", "Foot.L", 2, 3), ("footSlide", "Foot.R", 2, 3), ("balance", "Hips", 4, 5)}, result
    tail = analyze(folder, dict(name=rig.name, params=dict(bones=["Foot.L"], point="tail", frames=[1])))
    assert tail["trajectories"][0]["points"] == [[-.32, -.3, 0]], tail
    rejected(lambda: analyze(folder, dict(params=dict(frames=[3, 1]))), "increasing")
    rejected(lambda: analyze(folder, dict(params=dict(bones=["Missing"]))), "pose bones")
    rejected(lambda: analyze(folder, dict(params=dict(slideSpeed=-1))), "slideSpeed")
    assert workspace() == before

print("Evaluated mesh crossings, trajectory PNG, sliding, balance and workspace passed")


def helper(name):
    import importlib.util
    spec = importlib.util.spec_from_file_location(name, root / (name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


curves = helper("curves")
curves.edits = helper("edits")
rigging = helper("rigging")


def apply(tool, **params):
    report = tool.inspect(rig, params)
    json.dumps(report, allow_nan=False)
    tool.apply(rig, dict(params, token=report["token"]))


scene.frame_set(2)
pose = dict(action="pose", bone="Foot.L", channel="rotation", value=[30, 0, 0])
apply(curves, **pose)
assert abs(rig.pose.bones["Foot.L"].rotation_quaternion.x - .258819) < 1e-5
apply(curves, frame=2, **pose)
assert len(curves.inspect(rig, pose)["curves"]) == 4

channel = dict(channel="location", bone="Hips", component=0)
apply(curves, action="handles", frame=3, left=[2.5, .1], right=[3.5, .2], **channel)
fc = curves.edits.curves(rig).find(hip.path_from_id("location"), index=0)
assert fc.keyframe_points[2].handle_left_type == "FREE"
assert abs(fc.keyframe_points[2].handle_right.y-.2) < 1e-6
token = curves.inspect(rig, channel)["token"]
fc.keyframe_points[2].handle_right.y = .25
rejected(lambda: curves.apply(rig, dict(channel, action="smooth", token=token)), "changed")
fingerprint = curves.edits.fingerprint([fc])
rejected(lambda: apply(curves, action="retime", start=3, end=3, offset=1, **channel), "collide")
assert fingerprint == curves.edits.fingerprint([fc])
apply(curves, action="retime", start=3, end=3, offset=.25, **channel)
assert fc.keyframe_points[2].co.x == 3.25 and fc.keyframe_points[2].handle_right.x == 3.75
apply(curves, action="adjust", start=3, end=4, offset=.5, **channel)
assert fc.keyframe_points[2].co.y == .5 and fc.keyframe_points[3].co.y == 1.5
apply(curves, action="smooth", strength=1, **channel)
assert .9 < fc.keyframe_points[2].co.y < 1
apply(curves, action="shape", handleType="AUTO_CLAMPED", interpolation="SINE", easing="EASE_IN", **channel)
assert all(k.interpolation == "SINE" and k.easing == "EASE_IN" for k in fc.keyframe_points)
fc.lock = True
rejected(lambda: apply(curves, action="smooth", **channel), "locked")
fc.lock = False

ik = dict(action="ik", bone="Hips", targetBone="Foot.L", poleBone="Foot.R", poleAngle=30, chain=1)
rejected(lambda: apply(rigging, **dict(ik, targetBone="Hips")), "independent")
assert not hip.constraints
apply(rigging, **ik)
control = hip.constraints["Zero IK"]
assert control.is_valid and control.target == rig and control.pole_target == rig
assert control.subtarget == "Foot.L" and control.pole_subtarget == "Foot.R"
assert abs(control.pole_angle-.523599) < 1e-5
external = dict(action="ik", bone="Hips", target=cube.name, pole=other.name, chain=1, stretch=True)
apply(rigging, **external)
assert control.is_valid and control.pole_target == other and control.target == cube and control.use_stretch
apply(rigging, action="fk", bone="Hips")
assert control.mute
print("Pose keys, handle edits, guard checks, smoothing, timing and IK targets passed")
