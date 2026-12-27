"""blender -b --factory-startup --python-exit-code 1 --python tools/blender/tests/capture.py"""
import importlib.util
import json
from pathlib import Path
import tempfile

import bpy
from mathutils import Vector

spec = importlib.util.spec_from_file_location("capture", Path(__file__).parents[1] / "capture.py")
capture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(capture)

bpy.ops.object.armature_add(enter_editmode=True)
obj = bpy.context.object
upper = obj.data.edit_bones[0]
upper.name = "J_Bip_L_UpperArm"
lower = obj.data.edit_bones.new("mixamorig:LeftForeArm")
lower.head, lower.tail = upper.tail, (0, 0, 2)
lower.roll = .4
lower.parent = upper
bpy.ops.object.mode_set(mode="OBJECT")
obj.pose.bones[1].rotation_mode = "XYZ"
with tempfile.TemporaryDirectory() as root:
    capture.folder = Path(root)
    capture.ticket = "test"
    points = [[0, 0, 0, 1]] * 14
    points[2], points[4] = [1, 0, 0, 1], [1, 1, 0, 1]
    poses = [[ms, points] for ms in (0, 100, 200)]
    path = Path(root) / "capture.json"
    path.write_text(json.dumps(dict(ticket="test", poses=poses, sampled=3)))
    params = dict(action="retarget", token=capture.inspect(obj, {})["token"], start=8)
    poses[-1][0] += 10
    path.write_text(json.dumps(dict(ticket="test", poses=poses, sampled=3)))
    try:
        capture.apply(obj, params)
        raise AssertionError("Accepted stale clip")
    except ValueError as error:
        assert "changed" in str(error)
        assert not obj.animation_data
    params["token"] = capture.inspect(obj, {})["token"]
    capture.apply(obj, params)
    assert len(obj.animation_data.nla_tracks) == 1
    bpy.context.scene.frame_set(10)
    for bone, expected in zip(obj.pose.bones, ((1, 0, 0), (0, 1, 0))):
        assert (bone.vector.normalized() - Vector(expected)).length < .0001, bone.vector
    bpy.context.scene.frame_set(1)
    assert obj.pose.bones[0].vector.z > .99
    print("Capture stale guard, rolled FK chain and isolated NLA range passed.")
