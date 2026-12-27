"""Run with Blender --background --factory-startup --python-exit-code 1 --python ..."""
import sys
from pathlib import Path

import bpy

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import evaluation
import view

evaluation.view = view
source = bpy.data.objects["Cube"]
bpy.ops.mesh.primitive_cube_add(size=2.2, location=(1, .7, .15))
target = bpy.context.object
params = dict(target=target.name, goal="match", scale=True, action="correct")
start = source.location.copy(), source.scale.copy()


def rejected(report, message):
    try:
        evaluation.apply(source, dict(params, token=report["token"]))
    except ValueError as error:
        assert message in str(error), error
    else:
        raise AssertionError("Unexpectedly accepted fit")
    assert (source.location, source.scale) == start


# A topology-preserving edit to the reference invalidates the approved fit.
report = evaluation.inspect(source, dict(params, images=True))
assert len(report["views"]) == 3 and report["views"][0]["candidate"].startswith("iVBOR")
target.data.vertices[0].co.x += .1
target.data.update()
bpy.context.view_layer.update()
rejected(report, "Visual input changed")

# A dependency invisible in the preview can move the reference on apply.
# Both translation and scale must be restored before the error propagates.
follow = target.constraints.new("COPY_LOCATION")
follow.target = source
follow.use_offset = True
bpy.context.view_layer.update()
report = evaluation.inspect(source, params)
assert report["factor"] > 1 and report["after"] > report["before"]
rejected(report, "reference moved")

target.constraints.remove(follow)
bpy.context.view_layer.update()
report = evaluation.inspect(source, params)
evaluation.apply(source, dict(params, token=report["token"]))
assert source.scale.x > 1 and (source.location - target.location).length < .1
print("Visual fit verified")
