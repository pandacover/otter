"""Run with Blender --background --factory-startup --python-exit-code 1 --python ..."""
import importlib.util
import math
import struct
import tempfile
from pathlib import Path

import bpy
import numpy as np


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


def silhouette(path):
    image = bpy.data.images.load(str(path), check_existing=False)
    try:
        w, h = image.size
        pixels = np.empty((h, w, 4), dtype=np.float32)
        image.pixels.foreach_get(pixels.ravel())
        mask = (pixels != pixels[0, 0]).any(axis=2)
        y, x = np.nonzero(mask)
        assert x.size and min(x.min(), y.min(), w - 1 - x.max(), h - 1 - y.max()) > 8
        return mask
    finally:
        bpy.data.images.remove(image)


def comparison_moves(folder):
    mesh = bpy.data.meshes.new("Star")
    vertices = [(0, 0, 0)]
    for i in range(10):
        angle = math.pi / 2 + i * math.pi / 5
        radius = .024 * (.49 if i % 2 else 1)
        vertices.append((radius * math.cos(angle), 0, radius * math.sin(angle)))
    mesh.from_pydata(vertices, [], [(0, i, i % 10 + 1) for i in range(1, 11)])
    star = bpy.data.objects.new("Star", mesh)
    scene.collection.objects.link(star)
    layer.update()
    items = [dict(name=star.name, uid=star.session_uid)]
    saved = workspace()

    def move(location, camera=None):
        pair = stream.Comparison(folder, items, camera)
        report = {}
        pair.capture("before", report)
        star.location = location
        layer.update()
        pair.capture("after", report)
        assert report["before"] and report["after"] and workspace() == saved
        if camera:
            assert report["lens"] == camera["lens"]
        return silhouette(folder / "before.png"), silhouette(folder / "after.png")

    def shift(a, b):
        ax, bx = np.nonzero(a)[1], np.nonzero(b)[1]
        assert abs(np.ptp(ax) - np.ptp(bx)) <= 2
        return bx.mean() - ax.mean()

    first, last = move((-.045, -.023, -.011))
    assert shift(first, last) < -200
    back, restored = move((0, 0, 0))
    assert np.array_equal(first, restored) and np.array_equal(last, back)
    assert shift(*move((-.004, -.002, 0))) < -30
    lens = dict(angle="front", center=[0, 0, 0], scale=.18, orbit=[0, 0])
    move((0, 0, 0), dict(angle="front", lens=lens, frame=1, resolution=256))


original = workspace()
with tempfile.TemporaryDirectory() as tmp:
    folder = Path(tmp)
    path = folder / "view.png"

    def observe(actor, action, **params):
        result = stream.observe(folder, dict(op="stream", actor=actor, params=dict(action=action, **params)))
        assert workspace() == original
        if result["image"]:
            assert struct.unpack(">II", path.read_bytes()[16:24]) == (result["width"], result["height"])
        else:
            assert action == "stop" and not result["active"]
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
    contact = observe("A", "angles", lens=a["lens"])
    assert len(contact["angles"]) == 6 and contact["width"] == 288
    for angle, tile in zip(contact["angles"], contact["views"], strict=True):
        options, pixels = stream.rendered("A", tile["viewId"])
        assert options["lens"] == dict(a["lens"], angle=angle) and pixels.shape == (96, 96, 3)
    assert observe("A", "configure", pan=[.25, 0])["lens"] != a["lens"]
    # The tile label must not be mistaken for its selected object, and an
    # actor's last one-off observation wins over a still-running stream.
    face = stream.observe(folder, dict(op="view", actor="A", params=dict(
        set="face", resolution=96, views=[
            dict(name="front", angle="front", frame=1, selection=[cube.name], lights=[]),
            dict(name="profile", orbit=[65, 0], frame=3, selection=[other.name],
                 resolution=64, shading="lit", lights=["Light"], samples=1, denoise=False)])))
    front, profile = face["views"]
    assert (front["x"], profile["x"], profile["y"]) == (0, 112, 16)
    options, pixels = stream.rendered("A", profile["viewId"])
    assert options["lens"] == profile["lens"] and options["lens"]["orbit"] == [65, 0]
    assert options["frame"] == 3 and options["selection"] == {other.name: other.session_uid}
    assert options["lights"] == ["Light"] and pixels.shape == (64, 64, 4)
    assert workspace() == original
    # A script can replace an object while retaining its logical name. A read
    # immediately after the edit must not return any old pixels or advance time.
    name = other.name
    replacement = other.copy()
    scene.collection.objects.link(replacement)
    other.name = "Old target"
    replacement.name = name
    layer.update()
    stream.invalidate(folder)
    try:
        stream.rendered("A", profile["viewId"])
        raise AssertionError("Pre-edit tile was still pickable")
    except ValueError:
        pass
    fast = stream.feedback("A", dict(set="face", shading="solid"))
    assert all(tile["shading"] == "solid" for tile in fast["views"])
    assert fast["views"][1]["selection"] == {name: replacement.session_uid}
    assert stream.feedback("A")["views"][1]["shading"] == "lit"
    fresh = stream.observe(folder, dict(op="stream", actor="B", params=dict(action="read", strip=True)))
    assert fresh["frames"] == [5] and fresh["sequence"] > 4 and fresh["lens"] == b["lens"]
    assert stream.feedback("B")["selection"] == {name: replacement.session_uid}
    assert stream.director_view["actor"] == "B" and stream.director_view["frame"] == 5
    bpy.data.objects.remove(replacement, do_unlink=True)
    other.name = name
    layer.update()
    stream.invalidate(folder)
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
    profile_lens = dict(a["lens"], orbit=[65, 0])
    lit = stream.observe(folder, dict(op="view", actor="A", name=cube.name, frame=2,
                         params=dict(resolution=640, shading="lit", samples=2, lens=profile_lens)))
    assert lit["denoise"] and lit["width"] == 640 and lit["lens"] == profile_lens
    camera = stream.feedback("A")
    assert camera["frame"] == 2 and camera["shading"] == "lit" and camera["lens"] == profile_lens
    assert stream.rendered("A", lit["viewId"])[0] == camera
    assert workspace() == original and list(folder.iterdir()) == [path]

    def cached_before(camera):
        pair = stream.Comparison(folder, [dict(name=cube.name, uid=cube.session_uid)], camera, actor="A")
        report = {}
        view.render_pixels = fail  # A matching headless comparison must not run Cycles twice.
        try:
            pair.capture("before", report)
        finally:
            view.render_pixels = render
        assert report["before"] and (folder / "before.png").read_bytes() == path.read_bytes()
        assert "viewId" not in report and not any("viewId" in tile for tile in report.get("views", []))
        return pair, report

    cached_before(camera)
    reused = stream.observe(folder, dict(op="view", actor="A", params=dict(set="face")))
    assert reused["lenses"] == face["lenses"] and reused["viewIds"] != face["viewIds"]
    pair, report = cached_before(stream.feedback("A"))
    pair.capture("after", report)
    assert report["after"] and report["lenses"] == face["lenses"]
    assert [tile["frame"] for tile in report["views"]] == [1, 3]
    assert (folder / "after.png").read_bytes() == path.read_bytes() and workspace() == original

    stream.invalidate(folder, "A", report)
    next_id = report["views"][1]["viewId"]
    assert next_id not in reused["viewIds"] and stream.rendered("A", next_id)[0]["frame"] == 3

    # A named repeat can reuse the image but must issue fresh pick handles.
    view.render_pixels = fail
    try:
        repeat = stream.observe(folder, dict(op="view", actor="A", params=dict(set="face")))
        assert repeat["projection"] == reused["projection"] and repeat["lenses"] == reused["lenses"]
        assert repeat["viewIds"] != report["viewIds"] and path.read_bytes() == (folder / "after.png").read_bytes()
    finally:
        view.render_pixels = render

    # Invalidation forces a new render. A failed preview is reported on each side.
    stream.invalidate(folder)
    view.render_pixels = fail
    try:
        failed = {}
        for phase in ("before", "after"):
            pair.capture(phase, failed)
            assert failed[phase + "Error"] == "failed render"
        assert workspace() == original
    finally:
        view.render_pixels = render
    stream.reset()
    assert not stream._streams and stream.director_view is None

    # The playhead is at 9.25. Editing the middle key changes frame 2 only.
    pair = stream.Comparison(folder, [dict(name=cube.name, uid=cube.session_uid,
                                          edit=dict(kind="key", frame=2))], None)
    report = {}
    pair.capture("before", report)
    with view.at_frame(2):
        cube.location.x += 3
        cube.keyframe_insert(data_path="location", frame=2)
    pair.capture("after", report)
    assert report["frame"] == 2 and report["before"] and report["after"]
    assert (folder / "before.png").read_bytes() != (folder / "after.png").read_bytes()
    assert workspace() == original
    comparison_moves(folder)

print("Isolated viewport sampling and background rendering verified")
