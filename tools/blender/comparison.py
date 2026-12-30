"""Reference compositing and world-space segment residuals at one private frame."""
import hashlib
import importlib.util
import json
import math
from pathlib import Path

import bpy
import numpy as np
from mathutils import Quaternion, Vector


def sibling(name):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def pose(folder, cmd):
    p, source = cmd["params"], cmd["media"]
    obj = bpy.context.view_layer.objects.get(p.get("rig") or cmd.get("name") or "")
    if not obj or obj.type != "ARMATURE" or not (folder / "capture.json").is_file():
        return None
    data = json.loads((folder / "capture.json").read_bytes())
    if data["ticket"] != cmd["ticket"] or source["source"] != data.get("source"):
        return None
    desired = 1000 * (source["time"] - data["offset"])
    ms, points = min(data["poses"], key=lambda pair: abs(pair[0]-desired))
    if abs(ms - desired) > 200:
        return dict(unavailable="No nearby pose sample.")
    capture = sibling("capture")
    mapping = p.get("mapping") or capture.suggest(obj.pose.bones.keys())
    heading = Quaternion((0, 0, 1), math.radians(p.get("heading", 0)))
    scene = bpy.context.scene
    original = scene.frame_current, scene.frame_subframe
    residuals = []
    try:
        scene.frame_set(cmd["frame"])
        rig = obj.evaluated_get(bpy.context.evaluated_depsgraph_get())
        for role, name in mapping.items():
            i = capture.ROLES[role]
            a, z = points[i], points[i+2]
            visibility = min(a[3], z[3])
            if visibility < .35:
                continue
            bone = rig.pose.bones[name]
            actual = (rig.matrix_world.to_3x3() @ (bone.tail - bone.head)).normalized()
            expected = (heading @ (Vector(z[:3]) - Vector(a[:3]))).normalized()
            if actual.length and expected.length:
                residuals.append(dict(bone=name, angleDegrees=round(math.degrees(actual.angle(expected)), 2),
                                      depthDelta=round(actual.y - expected.y, 4), confidence=visibility))
    finally:
        scene.frame_set(original[0], subframe=original[1])
    return dict(sampleTime=data["offset"]+ms/1000, bones=sorted(residuals, key=lambda d:-d["angleDegrees"]),
                units="Angular error in degrees and signed world Y error in normalized segment lengths.")


def compare(folder, cmd):
    p, source = cmd["params"], cmd["media"]
    private = folder / ("media-" + hashlib.sha256(cmd["actor"].encode()).hexdigest())
    directory = Path(source["directory"])
    if not directory.name or directory.name != str(directory) or directory.name in (".", ".."):
        raise ValueError("Invalid reference frame.")
    reference = np.load(private / directory / "pixels.npy", allow_pickle=False)
    image = bpy.data.images.load(str(folder / "view.png"), check_existing=False)
    try:
        w, h = image.size
        image.colorspace_settings.is_data = True
        values = np.empty(w*h*4, dtype=np.float32)
        image.pixels.foreach_get(values)
        actual = np.rint(values.reshape(h, w, 4)[::-1, :, :3]*255).astype(np.uint8)
    finally:
        bpy.data.images.remove(image)
    rh, rw = reference.shape[:2]
    ratio = min(w/rw, h/rh)
    width, height = max(1, round(rw*ratio)), max(1, round(rh*ratio))
    left, top = (w-width)//2, (h-height)//2
    tile = np.zeros((h, w, 4), dtype=np.uint8)
    tile[top:top+height, left:left+width] = reference[(np.arange(height)*rh//height)[:,None],
                                                       np.arange(width)*rw//width]
    mode = p.get("mode", "side")
    if mode == "overlay":
        alpha = np.clip(p.get("opacity", .5), 0., 1.) * tile[:, :, 3:4] / 255
        pixels = np.rint(tile[:, :, :3]*alpha + actual*(1-alpha)).astype(np.uint8)
    elif mode == "side":
        pixels = np.concatenate([tile[:, :, :3], actual], axis=1)
    else:
        raise ValueError("Choose side or overlay.")
    sibling("view").publish(folder, pixels)
    return dict(mode=mode, frame=cmd["frame"], seconds=source["time"], size=[pixels.shape[1], h],
                pose=pose(private, cmd))
