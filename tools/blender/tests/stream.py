"""Run with Blender --background --factory-startup --python-exit-code 1 --python ..."""
import importlib.util
import struct
import tempfile
from pathlib import Path

import bpy


def helper(name):
    path = Path(__file__).resolve().parents[1] / (name + ".py")
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


view = helper("view")
stream = helper("stream")
stream.view = view
scene = bpy.context.scene
layer = bpy.context.view_layer
cube = layer.objects["Cube"]
other = cube.copy()
scene.collection.objects.link(other)
other.location.x = 4
for frame in (1, 3):
    cube.location.x = frame * .1
    cube.keyframe_insert(data_path="location", frame=frame)
scene.frame_set(9, subframe=.25)


def workspace():
    return (bpy.context.scene, scene.camera, scene.frame_current, scene.frame_subframe,
            layer.objects.active, tuple(o.name for o in layer.objects if o.select_get()),
            scene.render.filepath, scene.render.engine, tuple(cube.location),
            len(bpy.data.scenes), len(bpy.data.objects), len(bpy.data.cameras), len(bpy.data.worlds))


original = workspace()
with tempfile.TemporaryDirectory() as tmp:
    folder = Path(tmp)
    path = folder / "view.png"

    def observe(actor, action, **params):
        result = stream.observe(folder, dict(op="stream", actor=actor, params=dict(action=action, **params)))
        assert workspace() == original
        assert struct.unpack(">II", path.read_bytes()[16:24]) == (result["width"], result["height"])
        return result

    a = observe("A", "start", selection=[cube.name], resolution=96, angle="front", loop=[1, 3])
    b = observe("B", "start", selection=[other.name], resolution=64, frame=5, orbit=[45, -10], zoom=2)
    assert a["lens"] != b["lens"] and a["frame"] == 1 and b["frame"] == 5
    published = path.read_bytes()
    for _ in range(6):
        for current in stream._streams.values():
            current.due = 0
        stream.tick(folder)
    assert path.read_bytes() == published
    strip = observe("A", "read", count=4)
    assert strip["frames"] == [1, 2, 3, 1] and strip["width"] == 384 and strip["lens"] == a["lens"]
    assert observe("B", "read", strip=True)["frames"] == [5] * 4
    contact = observe("A", "angles")
    assert len(contact["angles"]) == 6 and contact["width"] == 288
    assert observe("A", "configure", pan=[.25, 0])["lens"] != a["lens"]
    assert not observe("B", "stop")["active"]

    def fail(*args):
        scene.camera = None
        cube.select_set(False)
        layer.objects.active = other
        raise RuntimeError("failed render")

    render = view.render_pixels
    view.render_pixels = fail
    try:
        observe("A", "configure", frame=2, shading="textured")
        raise AssertionError("Failed render accepted")
    except RuntimeError as error:
        assert str(error) == "failed render" and workspace() == original
    finally:
        view.render_pixels = render
    assert observe("A", "read")["shading"] == "solid"
    lit = stream.observe(folder, dict(op="view", actor="A", name=cube.name, frame=2,
                         params=dict(resolution=640, shading="lit", samples=2, lens=a["lens"])))
    assert lit["denoise"] and lit["width"] == 640 and lit["lens"] == a["lens"]
    assert workspace() == original and list(folder.iterdir()) == [path]
    stream.reset()
    assert not stream._streams

print("Isolated viewport sampling and background rendering verified")
