"""Run from the repo root with Blender 5.3.
blender -b --factory-startup --disable-autoexec --python-exit-code 1 -P tools/blender/tests/rigging.py
"""
from pathlib import Path
import runpy

import bpy

rigging = runpy.run_path(str(Path(__file__).resolve().parents[1] / "rigging.py"))
scene = bpy.context.scene
target = bpy.context.object
bpy.ops.object.armature_add()
rig = bpy.context.object
bone = rig.pose.bones[0]
bone.rotation_mode = "XYZ"
for frame, angle in [(3, .5), (7, -.5)]:
    bone.rotation_euler.x = angle
    bone.keyframe_insert(data_path="rotation_euler", frame=frame)

# The plant should override the original FK motion only inside its interval.
scene.frame_set(5)
anchor = bone.tail.copy()
plant = dict(action="plant", bone=bone.name, chain=1, start=4, end=6)
plant["token"] = rigging["inspect"](rig, plant)["token"]
rigging["apply"](rig, plant)
for frame in (3, 4, 6, 7):
    scene.frame_set(frame)
    planted = (bone.tail - anchor).length < 1e-4
    assert planted == (4 <= frame <= 6), (frame, tuple(bone.tail))

# Manual motion of a secondary target invalidates even an untouched rig.
ik = dict(action="ik", target=target.name, bone=bone.name, chain=1)
ik["token"] = rigging["inspect"](rig, ik)["token"]
target.location.x += .5
bpy.context.view_layer.update()
try:
    rigging["apply"](rig, ik)
except ValueError as error:
    assert "changed" in str(error)
else:
    raise AssertionError("Stale retargeting was accepted")
assert len(bone.constraints) == 1 and not bone.constraints[0].mute
