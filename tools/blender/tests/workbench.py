"""blender --background --factory-startup --python-exit-code 1 --python tools/blender/tests/workbench.py"""
import importlib.util
import json
import math
from pathlib import Path
import sys

import bpy

sys.dont_write_bytecode = True


def helper(name):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).parents[1] / (name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


modeling, shader, physics = map(helper, ("modeling", "shader", "physics"))


def study(module, obj, **params):
    result = module.inspect(obj, params)
    assert result["actions"] and len(json.dumps(result, allow_nan=False)) < 64 * 1024
    return result


def edit(module, obj, **params):
    token = study(module, obj)["token"]
    module.apply(obj, dict(params, token=token))


def reject(module, obj, **params):
    before = study(module, obj)["token"]
    params.setdefault("token", before)
    try:
        module.apply(obj, params)
    except ValueError:
        assert study(module, obj)["token"] == before
    else:
        raise AssertionError(f"Accepted invalid edit {params}")


def duplicate(name):
    obj = bpy.context.object.copy()
    obj.data = obj.data.copy()
    obj.name = name
    bpy.context.collection.objects.link(obj)
    obj.select_set(False)
    return obj


def workspace():
    ctx = bpy.context
    return ctx.object, set(ctx.selected_objects), ctx.mode, ctx.scene.frame_current, ctx.scene.frame_subframe


original = workspace()
sheet = bpy.data.meshes.new("Sheet")
sheet.from_pydata([(0, 0, 0), (1, 0, 0), (0, 1, 0), (0, 0, .05)], [], [(0, 1, 2)])
obj = bpy.data.objects.new("Cage", sheet)
bpy.context.collection.objects.link(obj)
basis = obj.shape_key_add(name="Basis")
pose = obj.shape_key_add(name="Expression")
pose.data[1].co.z = .75
obj.active_shape_key_index = 1
pose.value = .4
params = dict(action="proportional", indices=[0], radius=2, delta=[0, 0, 1], connected=True)
report = study(modeling, obj, **params)
assert report["sculpt"]["affected"] == 3 and sheet.vertices[0].co.z == 0
modeling.apply(obj, dict(params, token=report["token"]))
assert [v.co.z for v in sheet.vertices[:3]] == [1, .5, .5] and sheet.vertices[3].co.z < .1
assert pose.data[1].co.z == 1.25 and basis.data[1].co.z == .5
reject(modeling, obj, token=report["token"], **params)
reject(modeling, obj, action="vertices", positions=[[0, 0, 0, 0], [-1, 1, 1, 1]])
reject(modeling, obj, action="merge", indices=[0, 1])
edit(modeling, obj, action="vertices", positions=[[1, 1, 0, .1]])
assert math.isclose(pose.data[1].co.z - basis.data[1].co.z, .75, abs_tol=1e-6)
for brush in ("smooth", "grab", "pinch", "flatten", "inflate"):
    options = dict(action="brush", brush=brush, index=0, delta=[.2, 0, 0], radius=2, strength=.1)
    preview = study(modeling, obj, **options)["sculpt"]
    edit(modeling, obj, **options)
    for i, *xyz in preview["positions"]:
        assert list(sheet.vertices[i].co) == xyz
for action, kind, ids in [("merge", "vertex", [0, 1]), ("delete", "face", [0]),
                          ("bevel", "edge", [0]), ("dissolve", "edge", [0])]:
    cube = duplicate("Topology")
    before = study(modeling, cube)
    edit(modeling, cube, action=action, element=kind, indices=ids, amount=.05, segments=2)
    assert study(modeling, cube)["token"] != before["token"]
    if action == "delete":
        edit(modeling, cube, action="fill", indices=study(modeling, bpy.context.object, element="face")["members"])
        assert len(cube.data.polygons) == 6
print("Mesh edits and shape-key offsets passed.")

obj = duplicate("Surface")
mat = obj.active_material
tree = mat.node_tree
bsdf = next(n.name for n in tree.nodes if n.type == "BSDF_PRINCIPLED")
add = dict(op="add", type="ShaderNodeValue", node="Finish", location=[-300, 120])
link = {"op": "link", "from": ["Finish", 0], "to": [bsdf, "Roughness"]}
reject(shader, obj, action="nodes", ops=[add, dict(link, to=["Missing", 0])])
initial = study(shader, obj)
edit(shader, obj, action="nodes", ops=[add, dict(op="set", node="Finish", output=0, value=.2), link])
assert obj.active_material == mat and tree.nodes[bsdf].inputs["Roughness"].is_linked
reject(shader, obj, token=initial["token"], action="remove", node="Finish")
report = study(shader, obj, offset=2)
assert report["nodeTree"][0]["node"] == "Finish"
tree.nodes["Finish"].outputs[0].default_value = .5
reject(shader, obj, token=report["token"], action="remove", node="Finish")
edit(shader, obj, action="nodes", ops=[dict(link, op="disconnect"),
     dict(op="set", node=bsdf, input="Roughness", value=.4), dict(op="remove", node="Finish")], singleUser=True)
assert obj.active_material != mat and "Finish" in tree.nodes and "Finish" not in obj.active_material.node_tree.nodes
edit(shader, obj, action="shader", **study(shader, obj)["graph"])
assert shader.preview(obj)
edit(shader, obj, action="set", node="Zero Surface", input="Metallic", value=.5)
assert shader.preview(obj) is None
print("Existing node edits, preflight, local copy and recipe compatibility passed.")

obj = duplicate("Dynamics")
obj.vertex_groups.new(name="Pins")
reject(physics, obj, action="configure", kind="cloth", settings={"vertex_group_mass": "Missing"})
reject(physics, obj, action="configure", kind="cloth", cache={"frame_start": 20, "frame_end": 4})
for kind, options in [
        ("cloth", dict(settings={"quality": 9, "vertex_group_mass": "Pins"},
                       collision={"use_self_collision": True}, cache={"frame_start": 2, "frame_end": 24})),
        ("collision", dict(settings={"cloth_friction": 2})),
        ("soft_body", dict(settings={"mass": 2, "use_goal": False})),
        ("hair", dict(settings={"count": 30, "hair_length": .25}, dynamics={"use_hair_dynamics": True},
                      cloth={"quality": 6, "bending_stiffness": .4})),
        ("particles", dict(settings={"count": 60, "lifetime": 12})),
        ("rigid", dict(bodyType="PASSIVE", settings={"collision_shape": "BOX", "friction": .2}))]:
    initial = study(physics, obj)
    edit(physics, obj, action="configure", kind=kind, **options)
    row, = study(physics, obj)["systems"]
    assert row["kind"] == kind
    for section, settings in options.items():
        if section == "bodyType":
            assert row["settings"]["type"] == settings
            continue
        for key, value in settings.items():
            actual = row[section][key]
            assert actual == value or math.isclose(actual, value, abs_tol=1e-6), (kind, key, actual)
    reject(physics, obj, token=initial["token"], action="remove", kind=kind)
    edit(physics, obj, action="remove", kind=kind)
    assert not study(physics, obj)["systems"]
    assert workspace() == original, (kind, workspace(), original)
print("Simulation settings, stale tokens and user workspace passed.")
