"""blender --background --factory-startup --python-exit-code 1 --python tools/blender/tests/sculpt.py"""
import importlib.util
from pathlib import Path

import bpy

spec = importlib.util.spec_from_file_location("modeling", Path(__file__).parents[1] / "modeling.py")
modeling = importlib.util.module_from_spec(spec)
spec.loader.exec_module(modeling)

# A retraced stroke must not double its height. The midpoint is not an
# explicit dab, so this also checks interpolation and the radial falloff.
mesh = bpy.data.meshes.new("Sheet")
mesh.from_pydata([(x, y, 0) for y in range(3) for x in range(5)], [],
                 [(i, i+1, i+6, i+5) for i in (0, 1, 2, 3, 5, 6, 7, 8)])
mesh.update()
obj = bpy.data.objects.new("Sheet", mesh)
bpy.context.collection.objects.link(obj)
settings = dict(action="sculpt", stroke=[0, 4, 0], radius=2, strength=0.5)
preview = modeling.inspect(obj, settings)
assert preview["sculpt"]["affected"] == 10
assert all(v.co.z == 0 for v in mesh.vertices)
modeling.apply(obj, dict(settings, token=preview["token"]))
assert [v.co.z for v in mesh.vertices] == [0.5]*5 + [0.25]*5 + [0]*5
assert list(mesh.vertices[4].co) == preview["sculpt"]["points"][1]
try:
    modeling.apply(obj, dict(settings, token=preview["token"]))
    raise AssertionError("Stale sculpt token accepted")
except ValueError as exc:
    assert "changed" in str(exc)
print("Sculpt preview, continuous retrace and stale-geometry protection passed.")


# A changed follower or an occupied slider must fail before any keys are added.
face = bpy.data.meshes.new("Face")
face.from_pydata([(x, y, 0) for y in (0, 1) for x in (-1, 0, 1)], [],
                 [(0, 1, 4, 3), (1, 2, 5, 4)])
face.update()
head = bpy.data.objects.new("Head", face)
lashes = bpy.data.objects.new("Lashes", face.copy())
for part in (head, lashes):
    bpy.context.collection.objects.link(part)
bpy.context.view_layer.update()
basis = head.shape_key_add(name="Basis")
smile = head.shape_key_add(name="Smile")
smile.data[2].co.z = .75
smile.value = .5
slider = dict(action="shapeKey", shapeKey="Nose", value=.6, links=[lashes.name])
study = modeling.inspect(head, slider)
assert study["shapePlan"]["createOn"] == [head.name, lashes.name]
lashes.data.vertices[0].co.z = .1
try:
    modeling.apply(head, dict(slider, token=study["token"]))
    raise AssertionError("Stale linked mesh accepted")
except ValueError as exc:
    assert "changed" in str(exc)
assert not lashes.data.shape_keys and "Nose" not in face.shape_keys.key_blocks


def edit(params):
    report = modeling.inspect(head, params)
    modeling.apply(head, dict(params, token=report["token"]))
    return report


edit(slider)
nose = head.active_shape_key
assert nose.name == "Nose" and nose.data[2].co == basis.data[2].co
assert abs(nose.value - .6) < 1e-6
edit(dict(slider, value=.25))
bpy.context.view_layer.update()
followers = lashes.data.shape_keys
assert len(followers.animation_data.drivers) == 1
graph = bpy.context.evaluated_depsgraph_get()
assert abs(followers.evaluated_get(graph).key_blocks["Nose"].value - .25) < 1e-6
try:
    modeling.apply(obj, dict(slider, token=modeling.fingerprint(obj, slider)))
    raise AssertionError("Existing driver replaced")
except ValueError as exc:
    assert "driver" in str(exc)
assert not mesh.shape_keys

# Cross the seam with a weighted grab on an inactive key. A hit between points
# retains its XYZ, and overlapping mirrored dabs never double the seam height.
head.active_shape_key_index = 1
group = head.vertex_groups.new(name="Mask")
group.add([0, 2], .5, "REPLACE")
group.add([1, 3], 1, "REPLACE")
mask = dict(indices=[0, 1, 2, 4], group=group.name)
grab = dict(action="brush", shapeKey="Nose", center=[.875, 0, 0], radius=2, brush="grab",
            delta=[.25, 0, .5], falloff="constant", symmetry="X", mask=mask)
plan = modeling.sculpt_plan(face, grab)
assert {i: list(v) for i, v in plan.items()} == {0: [-1.125, 0, .25], 1: [0, 0, .5], 2: [1.125, 0, .25]}
inverse = modeling.sculpt_plan(face, dict(grab, mask=dict(mask, invert=True)), obj=head)
assert set(inverse) == {0, 2, 3, 4, 5} and inverse[0].z == .25
before = [[tuple(v.co) for v in data] for data in (face.vertices, basis.data, smile.data)]
report = edit(grab)
assert report["index"] == 2 and report["center"] == grab["center"]
assert all(nose.data[i].co == xyz for i, xyz in plan.items())
move = edit(dict(action="move", shapeKey="Nose", index=2, delta=[0, 0, .25]))
assert move["cage"] == [[1.125, 0, .25]] and list(nose.data[2].co) == [1.125, 0, .5]
assert before == [[tuple(v.co) for v in data] for data in (face.vertices, basis.data, smile.data)]
print("Linked shape key, isolated edits, XYZ hit, weighted mask and symmetry passed.")
