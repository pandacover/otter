"""Trusted, full-access job. A disposable Blender process isolates Blender state.

This is not a security sandbox. Python has the same OS access as its caller.
"""
import contextlib
import io
import json
from pathlib import Path
import sys
import traceback

import bpy


def run():
    directory = Path(sys.argv[sys.argv.index("--") + 1])
    job = json.loads((directory / "request.json").read_text(encoding="utf-8"))
    log = io.StringIO()
    scope = {"__name__": "__main__", "bpy": bpy, "result": None}
    try:
        scene = bpy.context.scene
        layer = bpy.context.view_layer
        original = (scene.frame_current, scene.frame_subframe)
        active = layer.objects.active
        selected = {obj.session_uid for obj in layer.objects if obj.select_get()}
        if job.get("frame") is not None:
            scene.frame_set(job["frame"])
        if job.get("name"):
            target = bpy.context.view_layer.objects[job["name"]]
            bpy.ops.object.select_all(action="DESELECT")
            target.select_set(True)
            bpy.context.view_layer.objects.active = target
        with contextlib.redirect_stdout(log), contextlib.redirect_stderr(log):
            exec(compile(job["code"], "<Zero Studio>", "exec"), scope)
        bpy.context.view_layer.update()
        reply = {"result": scope["result"], "output": log.getvalue()[-16000:]}
        data = json.dumps(reply, allow_nan=False, default=str)
        if len(data) > 1024 * 1024:
            raise ValueError("Return a smaller result (1 MiB).")
        if job["publish"]:
            if bpy.context.mode != "OBJECT":
                bpy.ops.object.mode_set(mode="OBJECT")
            scene.frame_set(original[0], subframe=original[1])
            for obj in layer.objects:
                obj.select_set(obj.session_uid in selected, view_layer=layer)
            try:
                layer.objects.active = active
            except (ReferenceError, RuntimeError):
                layer.objects.active = None
            saved = bpy.ops.wm.save_as_mainfile(filepath=job["destination"],
                copy=True, relative_remap=True, check_existing=False)
            if "FINISHED" not in saved:
                raise RuntimeError("Could not save the edited scene.")
    except BaseException:
        data = json.dumps({"error": traceback.format_exc()[-8000:], "output": log.getvalue()[-4000:]})
    (directory / "result.json").write_text(data, encoding="utf-8")


run()
