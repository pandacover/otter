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
