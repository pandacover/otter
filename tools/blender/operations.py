"""Main-thread Studio transactions. Agent identity and exclusions come from Zero."""
import bpy
from contextlib import contextmanager
import json
from pathlib import Path
import subprocess
import tempfile
import time


locks = {}
python_job = None  # Bundled helper supplied by the bridge.


def stroke_items(cmd):
    for item in cmd.get("items", [cmd]):
        if item.get("tool") == "modeling":
            params = item["params"]
            if "pixel" in params or "pin" in params:
                yield item


def locate_strokes(folder, cmd, stream, picking, modeling):
    """Resolve every target on the original frame, before any batch writes."""
    located = []
    for item in stroke_items(cmd):
        obj = bpy.context.view_layer.objects[item["name"]]
        params = item["params"]
        options, pixels = (stream.rendered(cmd["actor"], params.get("viewId"))
                           if "pixel" in params or "viewId" in params else (None, None))
        resolved, hit = picking.resolve(obj, params, options, pixels)
        result = dict(hit=hit)
        if cmd["op"] == "study" and params.get("action") == "brush":
            plan = modeling.sculpt_plan(obj.data, resolved, obj=obj)
            result["overlay"] = picking.preview(folder, obj, resolved, options, pixels, plan)
        located.append(result)
    return located


def _resources(objects):
    # Blender's ID reference graph covers meshes, materials, armatures, actions,
    # drivers, modifiers, node groups and collection instances. Walk in the
    # direction of dependencies, never up to every user of a common scene.
    refs = {}
    for data, users in bpy.data.user_map().items():
        if isinstance(data, (bpy.types.Scene, bpy.types.Screen, bpy.types.WorkSpace)):
            continue
        for user in users:
            refs.setdefault(user, set()).add(data)

    def visit(obj):
        stack = [obj]
        seen = set()
        while stack:
            data = stack.pop()
            if data in seen:
                continue
            seen.add(data)
            stack.extend(refs.get(data, ()))
        return seen
    return {o: visit(o) for o in objects}


def access(cmd, objects, check_grant):
    """Check immediately before mutation, after the Rust queue and preflight."""
    actor, op = cmd["actor"], cmd["op"]
    params = cmd.get("params", {})
    now = time.monotonic()
    locks_copy = list(locks.items())
    for uid, (_, expires, _) in locks_copy:
        if expires <= now:
            locks.pop(uid)
    action = params.get("action") if op == "lock" else None
    if action == "release":
        ids = {obj.session_uid for obj in objects}
        for uid, (owner, _, _) in list(locks.items()):
            if actor == owner and (not ids or uid in ids):
                del locks[uid]
    elif action != "list":
        if op == "lock" and (action != "acquire" or not objects):
            raise ValueError("Acquire needs one or more object names. Use list or release otherwise.")
        check_grant(cmd)
        blocked = set(cmd.get("blocked", []))
        blocked.update(uid for uid, (owner, _, _) in locks.items() if owner != actor)
        if op in ("python", "rollback") and blocked:
            raise ValueError("Python needs exclusive access. A collaborator holds a scene lock.")
        if blocked:
            others = {o for o in bpy.data.objects if o.session_uid in blocked}
            shared = _resources(set(objects) | others)
            for other in others:
                for obj in objects:
                    conflict = shared[obj] & shared[other]
                    if conflict:
                        resource = other if other in conflict else min(conflict, key=lambda v: v.name_full)
                        raise ValueError(f"{obj.name} conflicts with locked or protected {other.name} via {resource.name_full}.")
        if op == "lock":
            seconds = max(5, min(1800, int(params.get("seconds", 180))))
            for obj in objects:
                locks[obj.session_uid] = (actor, now + seconds, obj.name)
    return {"locks": [dict(name=name, mine=owner == actor, seconds=round(expiry - now, 2))
                      for owner, expiry, name in locks.values()]}


@contextmanager
def workspace():
    """Keep selection, UI camera, playback cursor and viewport state local to the user."""
    c = bpy.context
    scene = c.scene
    layer = c.view_layer
    frame, sub = scene.frame_current, scene.frame_subframe
    camera = scene.camera
    active = layer.objects.active
    selected = {o.session_uid for o in layer.objects if o.select_get(view_layer=layer)}
    views = []
    for window in c.window_manager.windows:
        for area in window.screen.areas:
            if area.type != 'VIEW_3D':
                continue
            space = area.spaces.active
            region = space.region_3d
            views.append((space, space.shading.type, region.view_location.copy(),
                          region.view_rotation.copy(), region.view_distance,
                          region.view_perspective, region.view_camera_zoom,
                          tuple(region.view_camera_offset)))
    try:
        yield
    finally:
        if scene == c.scene and layer == c.view_layer:
            if c.mode != 'OBJECT' and bpy.ops.object.mode_set.poll():
                bpy.ops.object.mode_set(mode='OBJECT')
            if (frame, sub) != (scene.frame_current, scene.frame_subframe):
                scene.frame_set(frame, subframe=sub)
            if scene.camera != camera:
                scene.camera = camera
            for obj in layer.objects:
                wanted = obj.session_uid in selected
                if obj.select_get(view_layer=layer) != wanted:
                    obj.select_set(wanted, view_layer=layer)
            if active != layer.objects.active:
                layer.objects.active = active
            for space, shading, location, rotation, distance, perspective, zoom, offset in views:
                region = space.region_3d
                if shading != space.shading.type:
                    space.shading.type = shading
                for name, value in (("view_location", location), ("view_rotation", rotation),
                                    ("view_distance", distance), ("view_perspective", perspective),
                                    ("view_camera_zoom", zoom), ("view_camera_offset", offset)):
                    current = getattr(region, name)
                    if (tuple(current) if name == "view_camera_offset" else current) != value:
                        setattr(region, name, value)


def save_copy(path):
    saved = bpy.ops.wm.save_as_mainfile(filepath=str(path), copy=True, relative_remap=True,
                                        check_existing=False)
    if "FINISHED" not in saved or not path.is_file():
        raise RuntimeError("Could not preserve the source scene.")


def run_python(folder, cmd, check_grant, studio_update, recovered):
    """Zero authorizes exclusive access before this main-thread transaction."""
    params = cmd["params"]
    publish = params.get("publish", True)
    request = {"code": params["code"], "name": cmd.get("name"), "frame": cmd.get("frame")}
    if publish:
        if not bpy.app.background:
            raise ValueError("Use a headless checkpoint branch to publish Python changes. Set publish=false to inspect a copy.")
        # Never write through the source file, even when the last job recovered
        # from one of our own backups. Keep a readable .blend on failed reload.
        backup = folder / "python-start.blend"
        if Path(bpy.data.filepath) == backup:
            backup = folder / "python-retry.blend"
        save_copy(backup)
        check_grant(cmd)
        try:
            reply = python_job.execute(request, studio_update)
            if "error" in reply:
                raise ValueError(reply["error"] + reply.get("output", ""))
            check_grant(cmd)
        except BaseException as exc:
            try:
                result = bpy.ops.wm.open_mainfile(filepath=str(backup), load_ui=False, use_scripts=False)
                if "FINISHED" not in result:
                    raise RuntimeError("Blender could not reopen the backup.")
            except Exception as recovery_error:
                raise RuntimeError(f"Python failed. Restore {backup} before continuing. {recovery_error}") from exc
            recovered()
            raise ValueError(f"Python failed. Restored the previous scene. {exc}") from exc
        return dict(reply, published=True)

    # Explicit unpublished requests still run in an isolated Blender process.
    with tempfile.TemporaryDirectory(dir=folder, prefix="job-") as tmp:
        directory = Path(tmp)
        source = directory / "input.blend"
        save_copy(source)
        (directory / "request.json").write_text(json.dumps(request), encoding="utf-8")
        check_grant(cmd)
        try:
            child = subprocess.run([bpy.app.binary_path, "--background", "--factory-startup",
                "--disable-autoexec", "--threads", "2", str(source), "--python-exit-code", "1",
                "--python", str(folder / "python_job.py"), "--", tmp], stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=180,
                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        except subprocess.TimeoutExpired:
            raise RuntimeError("Python worker timed out. Its scene was not published.") from None
        path = directory / "result.json"
        if child.returncode or not path.is_file():
            raise RuntimeError("Python worker exited without submitting its scene.")
        reply = json.loads(path.read_text(encoding="utf-8"))
        if "error" in reply:
            raise ValueError(reply["error"] + reply.get("output", ""))
        return dict(reply, published=False)
