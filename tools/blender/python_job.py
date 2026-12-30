"""Trusted Studio scripts run on the main thread or on an unpublished copy."""
import contextlib
import io
import json
from pathlib import Path
import sys
import time
import traceback

import bpy


def execute(job, studio_update=None):
    """Detach script results from RNA before another job can change the scene."""
    log = io.StringIO()
    try:
        scene, layer = bpy.context.scene, bpy.context.view_layer
        original = (scene.frame_current, scene.frame_subframe)
        scene_id = scene.session_uid
        active = layer.objects.active.session_uid if layer.objects.active else None
        selected = {obj.session_uid for obj in layer.objects if obj.select_get()}
        if job.get("frame") is not None:
            scene.frame_set(job["frame"])
        if job.get("name"):
            target = layer.objects[job["name"]]
            bpy.ops.object.select_all(action="DESELECT")
            target.select_set(True)
            layer.objects.active = target

        code = compile(job["code"], "<Zero Studio>", "exec")
        stdout, stderr = sys.stdout, sys.stderr

        def update(*args, **kwargs):
            if studio_update:
                # Export notices belong to Blender's log, not the script's output.
                with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
                    return studio_update(*args, **kwargs)

        scope = {"__name__": "__main__", "bpy": bpy, "result": None, "studio_update": update}
        # Only visit the script's own top-level statements. Never run a preview
        # from Blender callbacks, other threads or inside an imported operator.
        due = time.monotonic() + .5

        def progress(frame, event, arg):
            nonlocal due
            if frame.f_code is not code:
                return None
            if event == "line" and time.monotonic() >= due:
                update(automatic=True)
                due = time.monotonic() + .5
            return progress

        with contextlib.redirect_stdout(log), contextlib.redirect_stderr(log):
            trace = studio_update and sys.gettrace() is None
            if trace:
                sys.settrace(progress)
            try:
                exec(code, scope)
            finally:
                if trace:
                    sys.settrace(None)
        bpy.context.view_layer.update()
        reply = {"result": scope["result"], "output": log.getvalue()[-16000:]}
        data = json.dumps(reply, allow_nan=False, default=str)
        if len(data) > 1024 * 1024:
            raise ValueError("Return a smaller result (1 MiB).")
        if studio_update:
            if bpy.context.mode != "OBJECT" and bpy.ops.object.mode_set.poll():
                bpy.ops.object.mode_set(mode="OBJECT")
            # Scripts can replace or delete any object, including the active one.
            scene, layer = bpy.context.scene, bpy.context.view_layer
            if scene.session_uid == scene_id:
                if (scene.frame_current, scene.frame_subframe) != original:
                    scene.frame_set(original[0], subframe=original[1])
                focus = None
                for obj in layer.objects:
                    wanted = obj.session_uid in selected
                    if obj.select_get(view_layer=layer) != wanted:
                        obj.select_set(wanted, view_layer=layer)
                    if obj.session_uid == active:
                        focus = obj
                layer.objects.active = focus
        return json.loads(data)
    except BaseException:
        return {"error": traceback.format_exc()[-8000:], "output": log.getvalue()[-4000:]}


if __name__ == "__main__":
    directory = Path(sys.argv[sys.argv.index("--") + 1])
    request = json.loads((directory / "request.json").read_text(encoding="utf-8"))
    (directory / "result.json").write_text(json.dumps(execute(request)), encoding="utf-8")
