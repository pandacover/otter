"""Zero Studio session. Run via the Studio launcher or its one-time console command."""
import hashlib
import importlib.util
import json
import os
import time
import uuid
from collections import Counter
from pathlib import Path

import bpy
from mathutils import Color


def helper(name):
    # Load only bundled siblings, even inside an existing Blender process.
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


edits = helper("edits")
edits.modifiers = helper("modifiers")
view = helper("view")
stream = helper("stream")
stream.view = view
stream.analyze = lambda folder, cmd: helper("motion").analyze(folder, cmd)
operations = helper("operations")
display_file = ""
merge = helper("merge")
merge.edits = edits
incremental = helper("incremental")
activity = helper("activity")
zero_trace = helper("zero_trace")
recorder = None
workbench = {name: helper(name) for name in ("modeling", "rigging", "layers", "shader", "evaluation", "capture")}
workbench["layers"].edits = edits
workbench["evaluation"].view = view
source_path = os.environ.pop("ZERO_SOURCE_PATH", "") if bpy.app.background else ""
folder = Path(globals().get("ZERO_LINK") or os.environ.pop("ZERO_BLENDER_LINK"))
workbench["capture"].folder = folder
observer = None if bpy.app.background else helper("observer").Observer(folder)
# Only one Blender process can accept this session.
(folder / "claim").touch(exist_ok=False)
snapshot = ""
playback = None
last_report = 0
last_state = {}
last_id = None
ticket = uuid.uuid4().hex


def publish(name, value):
    temp = folder / (name + ".part")
    temp.write_text(json.dumps(value, ensure_ascii=False), encoding="utf-8")
    temp.replace(folder / name)


catalog = []
indices = {}
dirty = set()
baseline = {}
deltas = {}
catalog_key = None
catalog_frame = None
catalog_time = 0
layer = None


@bpy.app.handlers.persistent
def changed(scene, depsgraph):
    # Do no work on scene data here. The timer coalesces drag events and
    # never starts a blocking export on its own in an interactive session.
    if observer and not (bpy.context.screen and bpy.context.screen.is_animation_playing):
        observer.dirty = True
    for update in depsgraph.updates:
        if isinstance(update.id, bpy.types.Object):
            uid = update.id.original.session_uid
            dirty.add(uid)
            if update.is_updated_geometry and uid in incremental.geometry:
                incremental.changed.add(uid)
        elif isinstance(update.id, bpy.types.Material):
            mid = update.id.original.session_uid
            dirty.update(uid for uid, (mat, _) in incremental.surfaces.items() if mat == mid)


def plain_mesh(o):
    return (o.type == "MESH" and not o.parent and not o.animation_data and
            not o.modifiers and not o.constraints and not o.is_instancer and
            o.delta_location.length_squared == 0 and tuple(o.delta_scale) == (1, 1, 1)
            and tuple(o.delta_rotation_euler) == (0, 0, 0)
            and tuple(o.delta_rotation_quaternion) == (1, 0, 0, 0))


def record(o, counts=None):
    pose = edits.transform(o)
    uid = o.session_uid
    plain = bool(uid in baseline and o.name == baseline[uid][0] and plain_mesh(o))
    info = edits.material_info(o, counts)
    surface = edits.surface(o, counts)
    if plain:
        # Keep cumulative patches immutable for comparisons with last_state.
        delta = deltas.get(uid, {}).copy()
        incremental.patch(o, info, surface, delta)
        if delta or pose != baseline[uid][1]:
            delta.update(uid=uid, name=o.name, **pose)
            deltas[uid] = delta
    else:
        deltas.pop(uid, None)
    return dict(name=o.name, uid=uid, type=o.type, shader=workbench["shader"].preview(o), stamp=edits.stamp(o, surface), **pose,
                plain=plain and o.is_editable, **surface,
                vertices=len(o.data.vertices) if o.type == "MESH" else 0,
                bones=len(o.data.bones) if o.type == "ARMATURE" else 0,
                modifiers=[m.name for m in o.modifiers],
                materials=[s.name for s in o.material_slots],
                color=info["color"] if info and info["uid"] else None)


def state(refresh=False):
    global catalog, catalog_key, catalog_time, catalog_frame, layer, snapshot, ticket, indices, recorder
    c = bpy.context
    identity = (c.scene.session_uid, c.view_layer.as_pointer())
    if layer != identity:
        if observer:
            observer.stop()
        layer = identity
        ticket = uuid.uuid4().hex
        if recorder:
            recorder.close()
        recorder = zero_trace.Recorder(folder, ticket)
        bpy.app.driver_namespace["zero_trace"] = recorder
        snapshot = ""
        edits.history.clear()
        operations.locks.clear()
        stream.reset()
        baseline.clear()
        deltas.clear()
        incremental.reset()
    key = (ticket, len(c.view_layer.objects))
    frame = c.scene.frame_current_final
    rebuild = refresh or key != catalog_key or time.monotonic() - catalog_time > 12
    counts = None
    if rebuild or len(dirty) > 1:
        counts = Counter(o.data.session_uid for o in bpy.data.objects if o.type == "MESH")
    if rebuild:
        catalog = [record(o, counts) for o in c.view_layer.objects]
        indices = {item["uid"]: i for i, item in enumerate(catalog)}
        catalog_time = time.monotonic()
        catalog_key = key
    elif dirty or frame != catalog_frame:
        if frame != catalog_frame:
            catalog = [dict(o, stamp=edits.at_frame(o["stamp"], frame)) for o in catalog]
        else:
            catalog = catalog.copy()
        for uid in dirty:
            i = indices.get(uid)
            o = c.view_layer.objects.get(catalog[i]["name"]) if i is not None else None
            if not o or o.session_uid != uid:
                return state(refresh=True)
            catalog[i] = record(o, counts)
    dirty.clear()
    catalog_frame = frame
    selected = getattr(c, "selected_objects", None)
    if selected is None:
        selected = (o for o in c.view_layer.objects if o.select_get())
    obj = c.view_layer.objects.active
    scene = c.scene
    return dict(version=bpy.app.version_string, headless=bpy.app.background,
                file=display_file or bpy.path.basename(bpy.data.filepath) or "Untitled.blend",
                scene=scene.name, ticket=ticket, snapshot=snapshot,
                source=hashlib.sha256(os.fsencode(source_path or bpy.data.filepath or "scratch")).hexdigest(),
                playback=playback if snapshot else None, fps=scene.render.fps / scene.render.fps_base,
                mode=c.mode, frame=scene.frame_current, start=scene.frame_start, end=scene.frame_end,
                active=obj.name if obj else "", uid=obj.session_uid if obj else 0,
                material=edits.material_info(obj, counts), selected=[o.name for o in selected], objects=catalog,
                history=[entry.copy() for entry, *_ in reversed(edits.history)],
                deltas=list(deltas.values()))


def animation_range():
    scene = bpy.context.scene
    count = scene.frame_end - scene.frame_start + 1
    # Bound the work of sampling every frame during a sync.
    if count < 2 or count > 3600:
        return None
    for obj in bpy.context.view_layer.objects:
        if not obj.visible_get():
            continue
        for source in (obj, getattr(obj.data, "shape_keys", None)):
            data = getattr(source, "animation_data", None)
            if data and (data.action or data.nla_tracks or data.drivers):
                return dict(start=scene.frame_start, end=scene.frame_end,
                            fps=scene.render.fps / scene.render.fps_base)
    return None


def export_preview(key):
    global snapshot, playback
    path = folder / "next.glb"
    options = dict(filepath=str(path), check_existing=False, export_format="GLB",
                   use_visible=True, use_active_scene=True, export_extras=False)
    timing = animation_range()
    if timing:
        scene = bpy.context.scene
        frame, subframe = scene.frame_current, scene.frame_subframe
        try:
            # Bake the evaluated timeline as ONE clip, including constraints
            # and animated props. Exporting every stored action mixes takes.
            result = bpy.ops.export_scene.gltf(**options, export_animations=True,
                export_animation_mode="SCENE", export_anim_scene_split_object=False,
                export_frame_range=True, export_anim_slide_to_zero=True,
                export_current_frame=False, export_apply=False, export_skins=True,
                export_morph=True)
            if "FINISHED" not in result or not path.exists() or path.stat().st_size > 256 * 1024**2:
                timing = None
        except Exception as error:
            print("Zero Studio: using static preview:", error, flush=True)
            timing = None
        finally:
            if (scene.frame_current, scene.frame_subframe) != (frame, subframe):
                scene.frame_set(frame, subframe=subframe)
    if not timing:
        result = bpy.ops.export_scene.gltf(**options, export_animations=False,
            export_current_frame=True, export_apply=True, export_skins=False, export_morph=False)
    if "FINISHED" not in result or not path.is_file():
        raise ValueError("No preview exported. Check visible meshes in Blender.")
    path.replace(folder / "preview.glb")
    playback = timing
    snapshot = key
    deltas.clear()
    baseline.clear()
    incremental.reset()
    if not timing:
        counts = Counter(o.data.session_uid for o in bpy.data.objects if o.type == "MESH")
        objects = bpy.context.view_layer.objects
        parents = {o.parent.session_uid for o in objects if o.parent}
        # The viewport keeps original glTF node names. Library duplicates
        # cannot be addressed unambiguously by name and need a full export.
        names = Counter(o.name for o in objects)
        for o in objects:
            if (o.session_uid not in parents and names[o.name] == 1 and plain_mesh(o)
                    and o.visible_get()):
                baseline[o.session_uid] = (o.name, edits.transform(o))
                incremental.remember(o, edits, counts)


def apply_color(command, current):
    obj = bpy.context.view_layer.objects.active
    info = current["material"]
    if (not info or not info["editable"] or command.get("uid") != current["uid"]
            or info != command.get("material")):
        raise ValueError("Object or material changed, or the shader is linked. Refresh first.")
    code = command["color"]
    if len(code) != 7 or not code.startswith("#"):
        raise ValueError("Expected a hex color.")
    rgb = Color(tuple(n / 255 for n in bytes.fromhex(code[1:]))).from_srgb_to_scene_linear()
    mat = obj.active_material
    if mat is None:
        mat = bpy.data.materials.new("Zero Accent")
        if obj.material_slots:
            obj.active_material = mat
        else:
            obj.data.materials.append(mat)
    socket = edits.base_color(mat)
    if socket:
        socket.default_value = (*rgb, socket.default_value[3])
    mat.diffuse_color = (*rgb, mat.diffuse_color[3])
    bpy.context.view_layer.update()
    if bpy.ops.ed.undo_push.poll() and not bpy.app.background:
        bpy.ops.ed.undo_push(message="Zero • Change material color")


def check_grant(cmd):
    if cmd.get("epoch"):
        grant = folder / "grant"
        if not grant.exists() or grant.read_text() != cmd["epoch"]:
            raise ValueError("Live editing was paused. Inspect again before continuing.")


def require_idle(c):
    if (c.window_manager.is_interface_locked or (c.screen and c.screen.is_animation_playing)
            or any(getattr(w, "modal_operators", ()) for w in c.window_manager.windows)):
        raise ValueError("Finish the current Blender operation or pause playback first.")


def reset_after_load(source, label, *, new_ticket=False):
    # A successful full-scene edit replaces Blender IDs. Keep the source identity
    # for pins and the agent's permissions, invalidate every cached handle.
    global source_path, display_file, catalog_key, layer, snapshot, playback, recorder, ticket
    if new_ticket:
        # Blender may assign fresh IDs on load. No previous protection or
        # role should silently attach to a different object after recovery.
        ticket = uuid.uuid4().hex
    source_path, display_file = source, label
    layer = (bpy.context.scene.session_uid, bpy.context.view_layer.as_pointer())
    catalog_key = None
    snapshot, playback = "", None
    edits.history.clear()
    baseline.clear()
    dirty.clear()
    deltas.clear()
    incremental.reset()
    operations.locks.clear()
    stream.reset()
    if recorder:
        recorder.close()
    recorder = zero_trace.Recorder(folder, ticket)
    bpy.app.driver_namespace["zero_trace"] = recorder


def capture_context(cmd):
    actor = cmd.get("proposalActor") or cmd.get("actor", "You")
    module = workbench["capture"]
    module.ticket = ticket
    module.folder = folder if actor == "You" else folder / ("media-" + hashlib.sha256(actor.encode()).hexdigest())


def workbench_tool(tool):
    if tool in ("curves", "physics", "retarget") and tool not in workbench:
        workbench[tool] = helper("transfer" if tool == "retarget" else tool)
        workbench[tool].edits = edits
        if tool == "retarget":
            workbench[tool].capture = workbench["capture"]
    return workbench.get(tool)


def preview_pair(items, phase, report, camera):
    # Use a separate, fixed lens. A transform must not reframe itself between
    # the two images or overwrite the agent's stream cursor.
    selection = {item["name"]: item["uid"] for item in items if item.get("name")}
    shade = any(item.get("tool") == "shader" for item in items)
    options = dict(selection=selection, resolution=512, shading="textured" if shade else "solid",
                   samples=4, denoise=True)
    if camera:
        options.update(camera)
    angle = options.get("angle", "iso")
    if report.get("lens"):
        options["lens"] = report["lens"]
    for attempt in range(2):
        try:
            pixels, meta = view.draw(folder, options, [angle])
            view.publish(folder, pixels)
            (folder / "view.png").replace(folder / (phase + ".png"))
            report[phase] = True
            report["lens"] = meta.get("lens")
            report["frame"] = meta["frame"]
            report["shading"] = meta["shading"]
            return
        except Exception as exc:
            if attempt:
                report[phase + "Error"] = str(exc)
            # Deleted targets, armatures without meshes or unavailable lighting.
            options.update(selection={}, shading="solid")
            angle = "iso"


def live_edit(cmd, current):
    require_idle(bpy.context)
    items = cmd.get("items", [cmd])
    actor = cmd["actor"]
    objects = [edits.resolve(item) for item in items if "name" in item]
    if cmd["op"] != "python":
        for item, obj in zip(items, objects, strict=True):
            if not obj.is_editable or item.get("stamp") != edits.stamp(obj):
                raise ValueError(f"{obj.name} changed or is read-only. Inspect it again.")
    operations.access(cmd, objects, check_grant)
    report = {}
    camera = stream.feedback(actor)
    # A private timeline or material render must stay off the user's UI
    # thread. Snapshot before the write, then let the observer render both.
    defer = observer and (actor in observer.streams or any(i.get("tool") == "shader" for i in items))
    if defer:
        try:
            path = folder / "feedback-source.blend"
            path.unlink(missing_ok=True)
            operations.save_copy(path)
            report["_observe"] = [i["name"] for i in items if i.get("name")]
        except Exception:
            defer = False
    if not defer:
        preview_pair(items, "before", report, camera)
    source = source_path or bpy.data.filepath or "scratch"
    if cmd["op"] == "python":
        report.update(operations.run_python(folder, cmd, check_grant))
        if report["published"]:
            reset_after_load(source, current["file"])
    else:
        # Check all targets against the same input before any write. Later
        # changes to one object may depend on earlier edits in this batch.
        structural = any(item["op"] == "create" for item in items)
        backup = folder / "batch-start.blend"
        if structural and bpy.app.background:
            operations.save_copy(backup)
        saved_history = list(edits.history)
        applied = []
        try:
            with operations.workspace():
                for index, (item, obj) in enumerate(zip(items, objects, strict=True)):
                    check_grant(cmd)
                    if item["op"] == "edit":
                        step = dict(item, id=cmd["id"] + ("-" + str(index) if len(items) > 1 else ""),
                                    actor=actor, epoch=cmd["epoch"], stamp=edits.stamp(obj))
                        applied.append(edits.apply(step, check_grant)["id"])
                    else:
                        capture_context(cmd)
                        workbench_tool(item["tool"]).apply(obj, item["params"])
                    dirty.add(obj.session_uid)
                    bpy.context.view_layer.update()
        except Exception as exc:
            if structural and bpy.app.background:
                if "FINISHED" not in bpy.ops.wm.open_mainfile(filepath=str(backup), load_ui=False, use_scripts=False):
                    raise RuntimeError("Batch failed. Restore the last checkpoint before continuing.") from exc
                reset_after_load(source, current["file"], new_ticket=True)
                raise ValueError(f"Structural change reverted. Refresh the session. {exc}") from exc
            if structural:
                raise RuntimeError(f"Stopped during a structural change. Inspect the scene before retrying. {exc}") from exc
            for change_id in reversed(applied):
                edits.undo({"changeId": change_id})
                bpy.context.view_layer.update()
            edits.history.clear()
            edits.history.extend(saved_history)
            raise
        report["count"] = len(items)
        if not bpy.app.background and bpy.ops.ed.undo_push.poll():
            bpy.ops.ed.undo_push(message="Zero • Live edit")
    if not defer:
        preview_pair(items, "after", report, camera)
    # Re-use the current GLB when the existing fast channel already tracks
    # every edit. Otherwise export just once, after the complete transaction.
    def incremental_edit(item):
        if item["op"] != "edit":
            return False
        kind, uid = item["edit"]["kind"], item["uid"]
        return ((kind in edits.channels and uid in baseline and plain_mesh(edits.resolve(item)))
                or (kind in ("color", "roughness", "metallic") and uid in incremental.surfaces))

    if report.get("published") is not False and not all(map(incremental_edit, items)):
        try:
            with operations.workspace():
                export_preview(cmd["id"])
        except Exception as exc:
            report["syncError"] = "Applied. Studio GLB refresh failed. " + str(exc)
    return report


def execute(cmd):
    c = bpy.context
    op = cmd["op"]
    current = state()
    if (cmd.get("ticket") != ticket or cmd.get("scene") != current["scene"]
            or cmd.get("file") != current["file"]):
        raise ValueError("Scene changed. Refresh the Blender connection.")
    if op == "copy" and bpy.app.background:
        result = bpy.ops.wm.save_as_mainfile(filepath=str(folder / "copy.blend"),
            copy=True, check_existing=False, relative_remap=False)
        if "FINISHED" not in result:
            raise ValueError("Blender could not create a copy.")
        return
    if observer and observer.needs_copy(cmd):
        if cmd.get("name"):
            edits.resolve(cmd)
        if c.window_manager.is_interface_locked:
            raise ValueError("Blender is busy. Wait for the current operation.")
        if op == "stream":
            stream.transfer(cmd)
        observer.submit(cmd, operations.save_copy)
        return
    if op in ("view", "stream"):
        if cmd.get("name"):
            edits.resolve(cmd)
        return stream.observe(folder, cmd)
    if c.mode != "OBJECT":
        raise ValueError("Switch Blender to Object Mode first.")
    if cmd.get("actor", "You") != "You":
        if op == "rollback":
            if not bpy.app.background:
                raise ValueError("Restore in a headless session.")
            require_idle(c)
            operations.access(cmd, [], check_grant)
            path = Path(cmd["restorePath"])
            if not path.is_file() or path.name != "scene.blend":
                raise ValueError("Checkpoint unavailable.")
            if "FINISHED" not in bpy.ops.wm.open_mainfile(filepath=str(path), load_ui=False, use_scripts=False):
                raise RuntimeError("Could not restore the checkpoint.")
            reset_after_load(str(path), cmd["sourceFile"], new_ticket=True)
            try:
                export_preview(cmd["id"])
            except Exception as exc:
                return dict(restored=True, syncError=str(exc))
            return dict(restored=True)
        if op in ("edit", "create", "batch", "python"):
            return live_edit(cmd, current)
        if op == "lock":
            names = cmd["params"].get("names", [])
            if cmd.get("name"):
                names = [*names, cmd["name"]]
            targets = [c.view_layer.objects[name] for name in names]
            return operations.access(cmd, targets, check_grant)
    if op == "checkpoint":
        require_idle(c)
        # Only the desktop host supplies the newly allocated checkpoint path.
        # Remap relative assets from the original file into that final location.
        path = Path(cmd["checkpointPath"])
        if (not path.is_absolute() or not path.parent.is_dir() or path.suffix.lower() != ".blend"
                or path.exists() or path.is_symlink()):
            raise ValueError("Expected a new managed checkpoint destination.")
        result = bpy.ops.wm.save_as_mainfile(filepath=str(path), copy=True,
            check_existing=False, relative_remap=True)
        if "FINISHED" not in result or not path.is_file():
            raise ValueError("Blender could not save the checkpoint.")
        if cmd.get("manifest"):
            merge.save(path)
        try:
            pixels, _ = view.draw(folder, dict(resolution=288, shading="solid"), ["iso"])
            view.publish(folder, pixels)
            (folder / "view.png").replace(folder / "thumbnail.png")
            return dict(thumbnail=True)
        except Exception:
            return dict(thumbnail=False)
    if op == "mergePlan":
        require_idle(c)
        return merge.plan(cmd)
    if op == "details":
        dirty.add(cmd["uid"])
        return edits.details(cmd)
    if op == "motion":
        require_idle(c)
        with operations.workspace():
            return helper("motion").analyze(folder, cmd)
    if op == "reference":
        with operations.workspace():
            stream.observe(folder, cmd)
            return helper("comparison").compare(folder, cmd)
    if op == "diagnose":
        require_idle(c)
        with operations.workspace():
            return view.diagnose(cmd, edits.resolve(cmd))
    if op == "select":
        obj = c.view_layer.objects.get(cmd["name"])
        if not obj or obj.session_uid != cmd["uid"] or not obj.visible_get() or obj.hide_select:
            raise ValueError("The object is unavailable. Refresh the scene.")
        for old in c.view_layer.objects:
            if old.select_get():
                old.select_set(False)
        obj.select_set(True)
        c.view_layer.objects.active = obj
        return
    if op in ("study", "create"):
        capture_context(cmd)
        require_idle(c)
        obj = edits.resolve(cmd)
        module = workbench_tool(cmd.get("tool"))
        params = cmd.get("params", {})
        if not module or not isinstance(params, dict):
            raise ValueError("Unknown creation tool or invalid settings.")
        dirty.add(obj.session_uid)
        if op == "study":
            with operations.workspace():
                data = module.inspect(obj, params)
            data["stamp"] = edits.stamp(obj)
            return data
        if cmd.get("actor") != "You" or not obj.is_editable:
            raise ValueError("Only the scene owner can apply structural edits to local objects.")
        if cmd.get("stamp") != edits.stamp(obj):
            raise ValueError("The object changed. Inspect it again before applying.")
        module.apply(obj, params)
        c.view_layer.update()
        if not bpy.app.background and bpy.ops.ed.undo_push.poll():
            bpy.ops.ed.undo_push(message="Zero • " + cmd["tool"].title())
    elif op in ("edit", "undoEdit"):
        require_idle(c)
        entry = edits.apply(cmd, check_grant) if op == "edit" else edits.undo(cmd)
        c.view_layer.update()
        dirty.add(entry["uid"])
        if not bpy.app.background and bpy.ops.ed.undo_push.poll():
            bpy.ops.ed.undo_push(message="Zero • " + entry["edit"]["kind"])
        if (entry["edit"]["kind"] in edits.channels and entry["uid"] in baseline
                and plain_mesh(edits.resolve(entry))):
            return
        if (entry["edit"]["kind"] in ("color", "roughness", "metallic")
                and entry["uid"] in incremental.surfaces):
            return
    elif op == "mergeVersion":
        require_idle(c)
        merge.apply(cmd)
    elif op == "frame":
        n = cmd["frame"]
        if type(n) != int or not c.scene.frame_start <= n <= c.scene.frame_end:
            raise ValueError("Frame outside the scene range.")
        c.scene.frame_set(n)
        dirty.update(o.session_uid for o in c.view_layer.objects if o.animation_data)
        if snapshot and playback and playback["start"] <= n <= playback["end"]:
            return
    elif op == "color":
        apply_color(cmd, current)
        dirty.add(cmd["uid"])
        if cmd["uid"] in incremental.surfaces:
            return
    elif op != "sync":
        raise ValueError("Unknown Studio action.")
    try:
        export_preview(cmd["id"])
    except Exception as exc:
        if op != "sync":
            raise RuntimeError("Change applied. Preview failed, refresh before continuing. " + str(exc))
        raise


@bpy.app.handlers.persistent
def on_load(_):
    global ticket, snapshot, layer
    ticket = uuid.uuid4().hex
    snapshot = ""
    layer = None


def detach():
    if observer:
        observer.stop()
    if recorder:
        recorder.close()
        if bpy.app.driver_namespace.get("zero_trace") is recorder:
            del bpy.app.driver_namespace["zero_trace"]
    for handlers, fn in ((bpy.app.handlers.load_post, on_load),
                         (bpy.app.handlers.depsgraph_update_post, changed)):
        if fn in handlers:
            handlers.remove(fn)


def tick():
    global last_id, last_report, last_state
    try:
        if not folder.exists() or (folder / "stop").exists() or time.time() - (folder / "lease").stat().st_mtime > 90:
            detach()
            return None
        if recorder and recorder.pending:
            recorder.flush()
        if observer and observer.pending:
            command = observer.pending[0]
            reply = observer.poll()
            if reply:
                if command["ticket"] != ticket:
                    reply = dict(id=command["id"], error="Scene changed during observation.")
                if command["op"] == "feedback" and reply.get("error"):
                    reply = dict(id=command["id"], error="", result=dict(command["report"], previewError=reply["error"]))
                publish("reply.json", reply)
            else:
                (folder / "alive").touch()
                return 0.06
        request = folder / "request.json"
        if request.exists():
            cmd = json.loads(request.read_text(encoding="utf-8"))
            request.unlink()
            if cmd["id"] != last_id:
                last_id = cmd["id"]
                error = ""
                result = None
                targets = []
                actor = cmd.get("proposalActor") or cmd.get("actor", "You")
                try:
                    if time.time() > cmd["until"]:
                        raise ValueError("Request expired before Blender received it.")
                    if recorder and cmd.get("ticket") == ticket:
                        for item in cmd["items"] if cmd["op"] == "batch" else [cmd]:
                            if not item.get("name") or (actor == "You" and item["op"] == "details"):
                                continue
                            before = activity.sample(item)
                            targets.append((item, before))
                            if before and item["op"] in ("create", "edit"):
                                recorder.emit(actor, item["name"], "working", before)
                    result = execute(cmd)
                    if observer and observer.pending:
                        return 0.06
                    if observer and cmd["op"] in ("edit", "create", "batch", "undoEdit", "frame", "color"):
                        observer.dirty = True
                except Exception as exc:
                    error = str(exc)
                updated = state(refresh=bool(error) or snapshot == last_id)
                if recorder and cmd.get("ticket") == ticket:
                    for item, before in targets:
                        # Topology edits may reuse indices for unrelated elements.
                        params = item.get("params")
                        topology = isinstance(params, dict) and params.get("action") in ("extrude", "subdivide", "repair", "delete", "merge", "fill", "bevel", "dissolve")
                        phase = "applied" if item["op"] in ("edit", "create", "color", "python") else "inspect"
                        if error:
                            phase = "failed"
                        sample = before if error or topology else activity.sample(item, result) or before
                        recorder.emit(actor, item["name"], phase, sample, before if phase == "applied" else None)
                # Inspection requests usually leave the catalog untouched. Keep
                # its revision stable so viewers don't reload it for each query.
                if updated != last_state:
                    publish("state.json", updated)
                    last_state = updated
                if observer and isinstance(result, dict) and "_observe" in result:
                    names = result.pop("_observe")
                    try:
                        observer.submit(dict(op="feedback", actor=actor, id=last_id, ticket=ticket,
                                             report=result, targets=names), operations.save_copy)
                        return 0.06
                    except Exception as exc:
                        result["previewError"] = str(exc)
                publish("reply.json", dict(id=last_id, error=error, result=result))
        members = folder / "members.json"
        if members.exists():
            inbox = folder / "members.inbox"
            members.replace(inbox)
            policy = json.loads(inbox.read_text(encoding="utf-8"))
            inbox.unlink()
            if policy["ticket"] == ticket:
                keep = set(policy["members"])
                stream.prune(keep)
                if observer:
                    observer.prune(keep)
                operations.locks = {uid: entry for uid, entry in operations.locks.items() if entry[0] in keep}
        if not request.exists():
            stream.tick(folder)
        if time.monotonic() - last_report > (5 if bpy.app.background and last_state else 0.25):
            last_report = time.monotonic()
            updated = last_state if bpy.app.background and last_state else state()
            if updated != last_state:
                publish("state.json", updated)
                last_state = updated
            (folder / "alive").touch()
    except FileNotFoundError:
        if not folder.exists():
            detach()
            return None
    except Exception as exc:
        print("Zero Studio:", exc, flush=True)
    return 0.08


if bpy.app.background:
    # A saved pose-mode file otherwise opens without a usable preview. Never
    # change the mode of a user's interactive Blender session.
    if bpy.context.mode == "POSE":
        bpy.ops.object.mode_set(mode="OBJECT")
    # Only the new scratch session receives this file.
    asset = folder / "asset.glb"
    if asset.is_file():
        bpy.ops.wm.read_factory_settings(use_empty=True)
        result = bpy.ops.import_scene.gltf(filepath=str(asset))
        meshes = [o for o in bpy.context.view_layer.objects if o.type == "MESH"]
        if "FINISHED" not in result or not meshes:
            raise ValueError("Blender could not import a mesh from this model.")
        bpy.ops.object.select_all(action="DESELECT")
        meshes[0].select_set(True)
        bpy.context.view_layer.objects.active = meshes[0]
    while (interval := tick()) is not None:
        time.sleep(interval)
else:
    bpy.app.handlers.load_post.append(on_load)
    bpy.app.handlers.depsgraph_update_post.append(changed)
    bpy.app.timers.register(tick, first_interval=0.25, persistent=True)
