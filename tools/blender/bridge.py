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
picking = helper("picking")
picking.view = view
stream.analyze = lambda folder, cmd: helper("motion").analyze(folder, cmd)
operations = helper("operations")
operations.python_job = helper("python_job")
display_file = os.environ.pop("ZERO_STUDIO_FILE", "") if bpy.app.background else ""
source_id = os.environ.pop("ZERO_STUDIO_SOURCE", "") if bpy.app.background else ""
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
# Distinct untitled sessions must not inherit each other's surface comments.
if bpy.app.background and not (source_path or bpy.data.filepath):
    source_path = uuid.uuid4().hex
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
last_checkpoint = None
ticket = uuid.uuid4().hex


def retry_io(operation, *args, **kwargs):
    # On Windows, a concurrent reader or scanner can briefly deny replacement.
    # Retry only the file operation. Never run the Blender command again.
    for attempt in range(7):
        try:
            return operation(*args, **kwargs)
        except OSError as exc:
            if attempt == 6 or (not isinstance(exc, PermissionError) and getattr(exc, "winerror", 0) not in (5, 32, 33)):
                raise
            time.sleep(.01 * 2 ** attempt)


def publish(name, value):
    temp = folder / (name + ".part")
    retry_io(temp.write_text, json.dumps(value, ensure_ascii=False), encoding="utf-8")
    retry_io(temp.replace, folder / name)


def publish_state(updated):
    global last_state
    if updated != last_state:
        publish("state.json", updated)
        last_state = updated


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
                scene=scene.name, ticket=ticket, snapshot=snapshot, directorView=stream.director_view, progress=None,
                source=source_id or hashlib.sha256(os.fsencode(source_path or bpy.data.filepath or "scratch")).hexdigest(),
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
            if not data or not (data.action or data.nla_tracks or data.drivers):
                continue
            if (isinstance(source, bpy.types.Key) and not data.action and not data.nla_tracks
                    and all(workbench["modeling"].static_slider(curve) for curve in data.drivers)):
                continue
            return dict(start=scene.frame_start, end=scene.frame_end,
                        fps=scene.render.fps / scene.render.fps_base)
    return None


def export_preview(key, *, intermediate=False):
    global snapshot, playback, catalog_key
    path = folder / "next.glb"
    options = dict(filepath=str(path), check_existing=False, export_format="GLB",
                   use_visible=True, use_active_scene=True, export_extras=False)
    # Intermediate previews show this evaluation. Bake a playable clip only at commit.
    timing = None if intermediate else animation_range()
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
    retry_io(path.replace, folder / "preview.glb")
    catalog_key = None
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


def reset_after_load(source, label, *, new_ticket=False, recover=False):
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
    if recover:
        stream.invalidate(folder)
    else:
        stream.reset()
    if recorder:
        recorder.close()
    recorder = zero_trace.Recorder(folder, ticket)
    bpy.app.driver_namespace["zero_trace"] = recorder


def capture_context(cmd):
    actor = cmd.get("actor", "You")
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


def incremental_edit(item):
    if item["op"] == "create":
        return incremental.deformation(item)
    kind, uid = item["edit"]["kind"], item["uid"]
    return ((kind in edits.channels and uid in baseline and plain_mesh(edits.resolve(item)))
            or (kind in ("color", "roughness", "metallic") and uid in incremental.surfaces))


class LivePreview:
    """Publish intermediate evaluations without re-entering the command mailbox."""

    def __init__(self, cmd, report):
        self.cmd = cmd
        self.report = report
        self.changes = incremental.ScriptUpdates()
        self.full = False
        self.exported = False
        self.step = 0
        self.due = time.monotonic() + .25
        self.director = stream.director_view
        self.target = ""

    def collect(self):
        dirty.update(self.changes.transforms)
        self.full |= self.changes.rebuild or not self.changes.transforms.issubset(baseline)
        self.changes.clear()

    def update(self, label="", *, name=None, frame=None, angle=None, full=False, automatic=False):
        """studio_update() publishes now. Long scripts also yield at statement boundaries."""
        cmd = self.cmd
        if automatic and time.monotonic() < self.due:
            return
        check_grant(cmd)
        c = bpy.context
        if c.mode != "OBJECT" or layer != (c.scene.session_uid, c.view_layer.as_pointer()):
            return
        c.view_layer.update()
        if automatic and not (self.changes.transforms or self.changes.rebuild):
            return
        self.collect()
        self.full |= bool(full) or not snapshot
        actor = cmd["actor"]
        camera = stream.feedback(actor) or {}
        if angle is not None:
            camera = dict(angle=angle)
        if frame is not None:
            camera["frame"] = frame
        active = c.view_layer.objects.active
        target = name or cmd.get("name") or (active.name if active else "")
        self.target = getattr(target, "name", target)
        self.step += 1
        try:
            if self.full:
                if not bpy.app.background:
                    return  # Never run an intermediate export in a user's window.
                with operations.workspace():
                    export_preview(f"{cmd['id']}-{self.step}", intermediate=True)
                self.exported = True
                self.full = False
            stream.direct(actor, camera, name=self.target)
            updated = state()
            updated["progress"] = dict(actor=actor, step=self.step, label=str(label)[:160])
            publish_state(updated)
            self.report["updates"] = self.step
            (folder / "alive").touch()
        except Exception as exc:
            # A partially built mesh may not be exportable yet. Keep the last
            # good snapshot visible and retry the sync at the next complete step.
            self.full = True
            self.report["previewError"] = str(exc)
        finally:
            self.changes.clear()
            self.due = time.monotonic() + .25

    def restored(self, source, current):
        reset_after_load(source, current["file"], new_ticket=self.cmd["op"] != "python", recover=True)
        stream.director_view = self.director
        if current["snapshot"] or self.exported:
            export_preview(self.cmd["id"] + "-recovered")


def live_edit(cmd, current):
    global observer
    require_idle(bpy.context)
    items = cmd.get("items", [cmd])
    actor = cmd["actor"]
    objects = [edits.resolve(item) for item in items if "name" in item]
    if cmd["op"] != "python":
        for item, obj in zip(items, objects, strict=True):
            if not obj.is_editable or item.get("stamp") != edits.stamp(obj):
                raise ValueError(f"{obj.name} changed or is read-only. Inspect it again.")
    linked = {target for item, obj in zip(items, objects)
              if item.get("tool") == "modeling" and item["params"].get("links")
              for target in workbench["modeling"].linked_objects(obj, item["params"])}
    operations.access(cmd, [*objects, *linked], check_grant)
    report = {}
    private_stream = observer is not None and observer.owns(actor)
    camera = None if private_stream else stream.feedback(actor, cmd.get("feedback"))
    comparison = stream.Comparison(folder, items, camera, actor=actor)
    # A batch can change both appearance and position. Keep both scene
    # states so Cycles can render them after the shared framing is known.
    shader = any(i.get("tool") == "shader" for i in items)
    mixed = shader and any(i.get("tool") != "shader" for i in items)
    off_frame = comparison.options.get("frame") not in (None, bpy.context.scene.frame_current)
    needs_render = comparison.options["shading"] != "solid"
    defer = (private_stream or (not bpy.app.background and (shader or off_frame or needs_render))
             or (mixed and comparison.automatic))
    if defer:
        try:
            if observer is None:
                observer = helper("observer").Observer(folder)
            path = folder / "feedback-source.blend"
            path.unlink(missing_ok=True)
            operations.save_copy(path)
            if not private_stream and comparison.automatic:
                comparison.measure()
            report["_observe"] = [i["name"] for i in items if i.get("name")]
        except Exception:
            defer = False
    if not defer:
        comparison.capture("before", report)
    source = source_path or bpy.data.filepath or "scratch"
    progress = LivePreview(cmd, report)
    if cmd["op"] == "python":
        with progress.changes:
            report.update(operations.run_python(folder, cmd, check_grant, progress.update,
                                                lambda: progress.restored(source, current)))
        if report["published"]:
            progress.collect()
            # A script may have replaced the entire scene or view layer.
            state(refresh=True)
            # Keyframing a slider can start playback without changing this frame's geometry.
            progress.full = progress.full or not snapshot or animation_range() != playback
    else:
        # Check all targets against the same input before any write. Later
        # changes to one object may depend on earlier edits in this batch.
        structural = any(item["op"] == "create" for item in items)
        backup = folder / ("feedback-source.blend" if defer else "batch-start.blend")
        if structural and bpy.app.background and not defer:
            operations.save_copy(backup)
        # Show linked strokes together, without a full scene export between meshes.
        slider = (items[0].get("params") or {}).get("shapeKey")
        linked_strokes = slider and all(
            item.get("tool") == "modeling" and item["params"].get("action") == "brush"
            and item["params"].get("shapeKey") == slider for item in items)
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
                    progress.full |= not incremental_edit(item)
                    if index + 1 == len(items) or (progress.full and linked_strokes):
                        continue
                    if time.monotonic() >= progress.due or (not index and not progress.full):
                        progress.update(name=item["name"], frame=stream.target_frame([item]))
        except Exception as exc:
            if structural and bpy.app.background:
                if "FINISHED" not in bpy.ops.wm.open_mainfile(filepath=str(backup), load_ui=False, use_scripts=False):
                    raise RuntimeError("Batch failed. Restore the last checkpoint before continuing.") from exc
                progress.restored(source, current)
                raise ValueError(f"Structural change reverted. Refresh the session. {exc}") from exc
            if structural:
                raise RuntimeError(f"Stopped during a structural change. Inspect the scene before retrying. {exc}") from exc
            for change_id in reversed(applied):
                edits.undo({"changeId": change_id})
                bpy.context.view_layer.update()
            edits.history.clear()
            edits.history.extend(saved_history)
            stream.director_view = progress.director
            if progress.exported:
                export_preview(cmd["id"] + "-reverted")
            raise
        dirty.update(target.session_uid for target in linked)
        report["count"] = len(items)
        if not bpy.app.background and bpy.ops.ed.undo_push.poll():
            bpy.ops.ed.undo_push(message="Zero • Live edit")
    # Publish cheap edits before ray casting the comparison. A complex edit
    # gets a new preview and matching state after its export succeeds.
    same_scene = cmd.get("ticket") == ticket
    if same_scene and not private_stream and report.get("published") is not False:
        stream.direct(actor, comparison.options, report, name=progress.target, follow=not comparison.automatic)
        if not progress.full and not progress.exported:
            try:
                publish_state(state())
            except Exception as exc:
                report["previewError"] = str(exc)
    if not defer and comparison.automatic:
        comparison.capture("after", report)
    elif defer and not private_stream:
        try:
            if comparison.automatic:
                comparison.measure()
            report["_feedbackView"] = comparison.observer_view(actor)
        except Exception as exc:
            report["previewError"] = str(exc)
    if report.get("published") is not False and (progress.full or (progress.exported and animation_range())):
        try:
            with operations.workspace():
                export_preview(cmd["id"])
            # Let the director see the change while private Cycles views render.
            if not defer and not comparison.automatic:
                publish_state(state())
        except Exception as exc:
            report["syncError"] = "Applied. Studio GLB refresh failed. " + str(exc)
    if not defer and not comparison.automatic:
        comparison.capture("after", report)
    if same_scene and not private_stream:
        stream.direct(actor, comparison.options, report, name=progress.target, follow=not comparison.automatic)
    return report


def execute(cmd, previous=None):
    global source_id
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
    if not bpy.app.background and observer and observer.needs_copy(cmd):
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
            if cmd.get("after") is not None and cmd["after"] != previous:
                raise ValueError("Another command ran after the recovery save. Refresh before restoring.")
            if (not path.is_file() or path.name != "scene.blend"
                    or ("restoreBytes" in cmd and path.stat().st_size != cmd["restoreBytes"])):
                raise ValueError("Checkpoint unavailable or incomplete.")
            source = (source_path or bpy.data.filepath or "scratch") if cmd.get("sameSource") else str(path)
            if "FINISHED" not in bpy.ops.wm.open_mainfile(filepath=str(path), load_ui=False, use_scripts=False):
                raise RuntimeError("Could not restore the checkpoint.")
            source_id = cmd.get("sourceId") or (current["source"] if cmd.get("sameSource") else "")
            reset_after_load(source, cmd["sourceFile"], new_ticket=True, recover=bool(cmd.get("sameSource")))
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
        if incremental.deformation(cmd):
            return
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
            stream.invalidate(folder)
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


def observed(cmd, result):
    """The desktop observer returns framing asynchronously in a separate process."""
    actor = cmd.get("actor", "You")
    if isinstance(actor, dict):
        actor, options = actor["id"], actor["view"]
    elif cmd["op"] == "feedback":
        options = stream.director_view or {}
        if options.get("actor") != actor:
            options = {}
    else:
        options = dict(cmd.get("params") or {})
        if cmd.get("angle"):
            options["angle"] = cmd["angle"]
    name = cmd.get("name") or next(iter(cmd.get("targets", [])), "")
    if cmd["op"] in ("stream", "view", "reference", "feedback"):
        stream.direct(actor, options, result, name=name)
    elif name:
        stream.direct(actor, dict(frame=cmd.get("frame")), name=name)


def tick():
    global last_id, last_report, last_checkpoint
    try:
        if not folder.exists() or (folder / "stop").exists() or time.time() - (folder / "lease").stat().st_mtime > 90:
            detach()
            return None
        if recorder and recorder.pending:
            recorder.flush()
        cmd, located = None, None
        if observer and observer.pending:
            command = observer.pending[0]
            reply = observer.poll()
            if reply:
                if command["ticket"] != ticket:
                    reply = dict(id=command["id"], error="Scene changed during observation.")
                if command["op"] == "pick" and not reply.get("error"):
                    cmd, located = command["request"], reply["result"]
                elif not reply.get("error"):
                    observed(command, reply.get("result"))
                    publish_state(state())
                if command["op"] == "feedback" and reply.get("error"):
                    reply = dict(id=command["id"], error="", result=dict(command["report"], previewError=reply["error"]))
                if cmd is None:
                    publish("reply.json", reply)
            else:
                (folder / "alive").touch()
                return 0.06
        request = folder / "request.json"
        if cmd is None and request.exists():
            cmd = json.loads(request.read_text(encoding="utf-8"))
            request.unlink()
        if cmd is not None:
            if cmd["id"] != last_id:
                error = ""
                result = None
                targets = []
                actor = cmd.get("actor", "You")
                try:
                    if located is None and time.time() > cmd["until"]:
                        raise ValueError("Request expired before Blender received it.")
                    strokes = list(operations.stroke_items(cmd))
                    if strokes and cmd.get("ticket") == ticket:
                        if located is None and observer and observer.owns(actor):
                            observer.submit(dict(op="pick", id=cmd["id"], actor=actor, ticket=ticket,
                                                 request=cmd), operations.save_copy)
                            return 0.06
                        if located is None:
                            located = operations.locate_strokes(folder, cmd, stream, picking, workbench["modeling"])
                        for item, location in zip(strokes, located, strict=True):
                            hit = item["hit"] = location["hit"]
                            item["params"].update({k: hit[k] for k in ("center", "normal", "index")})
                    if recorder and cmd.get("ticket") == ticket:
                        for item in cmd["items"] if cmd["op"] == "batch" else [cmd]:
                            if not item.get("name") or (actor == "You" and item["op"] == "details"):
                                continue
                            before = activity.sample(item)
                            targets.append((item, before))
                            if before and item["op"] in ("create", "edit"):
                                recorder.emit(actor, item["name"], "working", before)
                    previous, last_checkpoint = last_checkpoint, None
                    last_id = cmd["id"]
                    result = execute(cmd, previous)
                    if located:
                        if cmd["op"] == "study":
                            result.update(located[0])
                            if result.get("overlay"):
                                result["image"] = True
                        else:
                            result["hits"] = [entry["hit"] for entry in located]
                    if observer and observer.pending:
                        return 0.06
                    op = cmd["op"]
                    if op == "checkpoint":
                        last_checkpoint = last_id
                    if op in ("edit", "create", "batch", "undoEdit", "frame", "color", "mergeVersion") or (
                            op == "python" and result.get("published")):
                        stream.invalidate(folder, actor, result)
                        if observer:
                            observer.dirty = True
                    if cmd.get("name") and op in ("details", "study", "diagnose", "motion"):
                        camera = None
                        if op == "study" and cmd.get("tool") == "modeling":
                            camera = result.get("overlay") or stream.feedback(actor)
                        stream.direct(actor, camera or dict(angle=cmd.get("angle"), frame=stream.target_frame([cmd])),
                                      name=cmd["name"])
                except Exception as exc:
                    last_id = cmd["id"]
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
                        if sample and phase == "applied" and cmd["op"] == "batch":
                            sample = dict(sample, batch=cmd["id"], batchSize=len(cmd["items"]))
                        recorder.emit(actor, item["name"], phase, sample, before if phase == "applied" else None)
                # Inspection requests usually leave the catalog untouched. Keep
                # its revision stable so viewers don't reload it for each query.
                publish_state(updated)
                if observer and isinstance(result, dict) and "_observe" in result:
                    names = result.pop("_observe")
                    try:
                        source = result.pop("_feedbackView", actor)
                        observer.submit(dict(op="feedback", actor=source, id=last_id, ticket=ticket,
                                             report=result, targets=names, feedback=cmd.get("feedback")), operations.save_copy)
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
        if last_state and last_state.get("directorView") != stream.director_view:
            publish_state(dict(last_state, directorView=stream.director_view))
        if time.monotonic() - last_report > (5 if bpy.app.background and last_state else 0.25):
            last_report = time.monotonic()
            updated = last_state if bpy.app.background and last_state else state()
            publish_state(updated)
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
