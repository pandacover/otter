"""blender --background --factory-startup --python-exit-code 1 --python tools/blender/tests/activity.py"""
import importlib.util
from pathlib import Path

import bpy


spec = importlib.util.spec_from_file_location("activity", Path(__file__).parents[1] / "activity.py")
activity = importlib.util.module_from_spec(spec)
spec.loader.exec_module(activity)

# Distinguish cage, armature and world coordinates. Reusing a stale index
# or multiplying a posed bone by the prop transform must fail this check.
mesh = bpy.data.meshes.new("Cage")
mesh.from_pydata([(0, 0, 0), (1, 0, 0), (0, 1, 0)], [], [(0, 1, 2)])
obj = bpy.data.objects.new("Prop", mesh)
bpy.context.collection.objects.link(obj)
obj.location, obj.scale = (10, 20, 30), (2, 3, 4)
bpy.context.view_layer.update()
cmd = dict(name=obj.name, uid=obj.session_uid, op="study", tool="modeling")
samples = activity.sample(dict(cmd, params=dict(element="face", index=0)))
assert samples["points"] == [[10, 20, 30], [12, 20, 30], [10, 23, 30]]
hit = dict(cmd, params=dict(point=[0, 1, 0]))
assert activity.sample(hit) is None
assert activity.sample(hit, dict(element="vertex", index=2))["points"] == [[10, 23, 30]]
stroke = dict(cmd, params=dict(stroke=[2, 0], radius=.5))
brush = activity.sample(stroke)
assert brush["points"] == [[10, 23, 30], [10, 20, 30]] and brush["radius"] == 2
assert activity.sample(dict(stroke, uid=-1)) is None
assert activity.sample(dict(cmd, params=dict(index=-1))) is None

# A resolved surface pick also carries a nearest index. The brush is between vertices.
dab = dict(action="brush", radius=.5, shapeKey="Nose")
for source in ({}, dict(viewId="front", pixel=[0, 12]), dict(pin={"worldAtCapture": [11, 20.75, 30]})):
    if source:
        pending = activity.sample(dict(cmd, params=dict(dab, **source)))
        assert pending["kind"] == "object" and "vertex" not in pending["detail"]
    target = dict(dab, center=[.5, .25, 0], **source)
    if source:
        target["index"] = 0
    brush = activity.sample(dict(cmd, op="create", params=target))
    assert brush["kind"] == "brush" and brush["points"] == [[11, 20.75, 30]] and brush["radius"] == 2
    assert "Nose" in brush["detail"] and "vertex" not in brush["detail"]
obj.shape_key_add(name="Basis")
obj.shape_key_add(name="Nose").data[0].co.z = .5
indexed = activity.sample(dict(cmd, params=dict(dab, index=0)))
assert "vertex 0" in indexed["detail"] and indexed["points"] == [[10, 20, 32]]

bpy.ops.object.armature_add(location=(2, 3, 4))
rig = bpy.context.object
bone = rig.pose.bones[0]
pose = dict(op="edit", name=rig.name, uid=rig.session_uid, edit=dict(kind="location", bone=bone.name))
grip = dict(cmd, op="create", tool="rigging", params=dict(action="grip", bone=bone.name, target=rig.name))
before = activity.sample(pose)
bone.location.x = 1
bpy.context.view_layer.update()
after = activity.sample(pose)
assert before["points"] == [[2, 3, 4], [2, 3, 5]]
assert after["points"] == activity.sample(grip)["points"] == [[3, 3, 4], [3, 3, 5]]
print("Studio tool samples follow the cage, brush and posed target in world space.")
