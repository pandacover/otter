"""One private viewport per Studio actor. Driven only by the Blender bridge timer."""
import math
import time
from collections import OrderedDict, deque

import bpy

analyze = None
view = None  # Injected by bridge.helper, never imported from the user's Python path.
_streams = OrderedDict()
_session = None
_generation = 0
director_view = None
_following = None
MAX_ACTORS = 16
MAX_FRAMES = 12
RING_BYTES = 8 * 1024 * 1024
ANGLES = ["front", "right", "back", "left", "top", "iso"]


def reset():
    global _session, director_view, _following
    _streams.clear()
    _session = director_view = _following = None


def direct(actor, options, info=None, *, name="", follow=False):
    """Expose only the framing of the last agent action, never its private ring."""
    global director_view, _following
    if not actor or actor == "You":
        return
    info = info or {}
    selection = info.get("selection") or options.get("selection") or ()
    if isinstance(selection, str):
        selection = [selection]
    target = info.get("name") or next(iter(selection), name)
    if target and target not in bpy.context.view_layer.objects:
        target = ""
    lens = info.get("lens", options.get("lens"))
    if info.get("lenses"):
        lens = info["lenses"][0]
    angle = (lens or {}).get("angle") or info.get("angle") or options.get("angle") or "iso"
    frame = info.get("frame", options.get("frame"))
    current = dict(actor=actor, name=target or "", angle=angle,
                   frame=bpy.context.scene.frame_current if frame is None else frame)
    for key in ("orbit", "pan", "zoom"):
        value = info.get(key, options.get(key))
        if value is not None:
            current[key] = value
    if lens:
        current.update(lens=lens, orbit=lens["orbit"])
    director_view = current
    _following = actor if follow else None


def target_frame(items):
    """Choose one affected time for both sides of an automatic comparison."""
    for item in reversed(items):
        edit = item.get("edit") or {}
        if edit.get("kind") == "moveKey":
            return edit.get("to")
        if edit.get("kind") == "keys" and edit.get("points"):
            points = edit["points"]
            return points[len(points) // 2].get("frame")
        if "frame" in edit or "frame" in item:
            return edit.get("frame", item.get("frame"))
    return None


def identity(obj):
    return (obj.type, bpy.path.abspath(obj.library.filepath) if obj.library else None)


def identities(selection):
    objects = bpy.context.view_layer.objects
    return {name: identity(objects[name]) for name in selection}


def rebind(expected, previous):
    """Only scan for ambiguous names when an object's identity has changed."""
    objects = bpy.context.view_layer.objects
    if all((obj := objects.get(name)) and obj.session_uid == previous[name]
           and identity(obj) == expected[name] for name in expected):
        return previous
    found = {}
    for obj in objects:
        if obj.name in expected:
            if obj.name in found or expected[obj.name] != identity(obj):
                raise ValueError("Inspection target changed. Reconfigure the selection.")
            found[obj.name] = obj.session_uid
    if len(found) != len(expected):
        raise ValueError("Inspection target removed. Reconfigure the selection.")
    return {name: found[name] for name in expected}


def invalidate(folder):
    """Keep private framing across a logical edit. No sample predates the edit."""
    global _session
    scene = bpy.context.scene
    _session = (str(folder), scene.session_uid, bpy.context.view_layer.as_pointer())
    for current in _streams.values():
        current.buffer.clear()
        current.due = 0.
        if not current.active:
            continue
        options = current.options
        try:
            options["selection"] = rebind(current.targets, options["selection"])
        except ValueError as exc:
            current.active = False
            current.error = str(exc)
            continue
        first = max(scene.frame_start, options["start"])
        end = min(scene.frame_end, options["end"])
        if first > end:
            first, end = scene.frame_start, scene.frame_end
        options.update(start=first, end=end)
        if options["frame"] is not None:
            lo, hi = (first, end) if options["loop"] else (scene.frame_start, scene.frame_end)
            options["frame"] = min(hi, max(lo, options["frame"]))


def feedback(actor):
    """A private stream takes priority over the observer's automatic view."""
    default = None
    if isinstance(actor, dict):
        actor, default = actor["id"], actor["view"].copy()
    current = _streams.get(actor)
    return current.options.copy() if current and current.active else default


class Comparison:
    """One Live Edit transaction. Never update the actor's stream or camera."""

    def __init__(self, folder, items, camera):
        self.folder = folder
        self.options = dict(selection={i["name"]: i["uid"] for i in items if i.get("name")},
                            resolution=512, samples=4, denoise=True, angle="iso",
                            shading="textured" if any(i.get("tool") == "shader" for i in items) else "solid")
        if camera:
            self.options.update(camera)
        else:
            self.options["frame"] = target_frame(items)
            angle = items[-1].get("angle")
            if angle in view.DIRECTIONS:
                self.options["angle"] = angle
        self.targets = identities(self.options["selection"])
        self.automatic = not camera
        self.surfaces = {}
        self.bounds = []

    def measure(self):
        """Save only world-space corners when Cycles renders the materials."""
        frame = self.options.get("frame")
        if not bpy.app.background and frame not in (None, bpy.context.scene.frame_current):
            return  # The observer will evaluate both copies on its private frame.
        with view.at_frame(frame):
            points = view.corners(view.meshes(self.options["selection"]))
        if len(points):
            self.bounds.append(points)

    def observer_view(self, actor):
        # The worker will rebind selections to each copy by name.
        options = self.options.copy()
        if self.automatic and self.bounds:
            options["lens"] = view.comparison_pose(self.bounds, options["angle"])[0]
        return dict(id=actor, view=options)

    def capture(self, phase, report):
        if phase == "after":
            try:
                self.options["selection"] = rebind(self.targets, self.options["selection"])
            except ValueError as exc:
                report["afterError"] = str(exc)
                return
        options = self.options.copy()
        if report.get("lens"):
            options["lens"] = report["lens"]
        for attempt in range(2):
            try:
                if self.automatic and self.options["shading"] == "solid":
                    # BVH, world vertices and colors are detached from Blender
                    # IDs. Keep them across geometry changes or file reloads.
                    with view.at_frame(options.get("frame")):
                        self.surfaces[phase] = view.geometry(view.meshes(options["selection"]))
                    break
                pixels, meta = view.draw(self.folder, options, [options["angle"]])
                view.publish(self.folder, pixels, phase + ".png")
                report.update(lens=meta.get("lens"), frame=meta["frame"], shading=meta["shading"])
                report[phase] = True
                break
            except Exception as exc:
                if attempt:
                    report[phase + "Error"] = str(exc)
                # A deleted target, a rig without meshes or unavailable lighting.
                options.update(selection={}, shading="solid", angle="iso")
        if phase == "after" and self.surfaces:
            self.render_pair(report)

    def render_pair(self, report):
        try:
            pose = view.comparison_pose([surface[1] for surface in self.surfaces.values()], self.options["angle"])
            frame = self.options.get("frame")
            report.update(lens=pose[0], frame=bpy.context.scene.frame_current if frame is None else frame,
                          shading="solid")
        except Exception as exc:
            report["previewError"] = str(exc)
            return
        for phase, surface in self.surfaces.items():
            try:
                pixels = view.solid(surface, pose, self.options["resolution"])
                view.publish(self.folder, pixels, phase + ".png")
                report[phase] = True
            except Exception as exc:
                report[phase + "Error"] = str(exc)


def transfer(cmd):
    """Move the actor to a background observer when it needs a private frame."""
    previous = _streams.pop(cmd["actor"], None)
    if previous and cmd["params"].get("action") == "configure":
        options = previous.options.copy()
        options["selection"] = list(options["selection"])
        for key in ("lens", "frame", "timeLimit"):
            options.pop(key, None)
        if "name" in cmd:
            options.pop("selection", None)
        cmd["params"] = dict(options, **cmd["params"])


def prune(actors):
    """Drop cached images as soon as their actors leave this session."""
    global director_view, _following
    for actor in list(_streams):
        if actor != "You" and actor not in actors:
            del _streams[actor]
    if director_view and director_view["actor"] not in actors:
        director_view = _following = None


def session(folder):
    global _session
    key = (str(folder), bpy.context.scene.session_uid, bpy.context.view_layer.as_pointer())
    if _session != key:
        reset()
        _session = key


def number(value, field, low, high, integer=False):
    if type(value) not in ((int,) if integer else (int, float)) or not low <= value <= high:
        raise ValueError(f"Use {'an integer' if integer else 'a number'} from {low} to {high} for {field}.")
    return value


def vector(value, field, limit, length=2):
    if not isinstance(value, (tuple, list)) or len(value) != length:
        raise ValueError(f"Use {length} numbers for {field}.")
    return [number(n, field, -limit, limit) for n in value]


def lens(value):
    if not isinstance(value, dict) or value.get("angle") not in tuple(view.DIRECTIONS):
        raise ValueError("Pass the lens returned by an orthographic observation.")
    return dict(angle=value["angle"], orbit=vector(value.get("orbit"), "orbit", 3600),
                center=vector(value.get("center"), "center", 1e10, 3),
                scale=number(value.get("scale"), "scale", 1e-8, 1e10))


def targets(cmd, params):
    name = cmd.get("name")
    names = params.get("selection", [name] if name else [])
    if isinstance(names, str):
        names = [names]
    if not isinstance(names, list) or len(names) > 32:
        raise ValueError("Select up to 32 objects by name.")
    result = {}
    for key in names:
        obj = bpy.context.view_layer.objects.get(key) if isinstance(key, str) else None
        if not obj or (key == name and cmd.get("uid") not in (None, obj.session_uid)):
            raise ValueError("Inspection target changed. Refresh the selection.")
        if obj.type not in ("MESH", "ARMATURE", "EMPTY"):
            raise ValueError("Choose meshes, a character armature or a parent empty.")
        result[key] = obj.session_uid
    return result


def settings(cmd, params, previous, streaming, sheet):
    """Build a candidate. A failed configure leaves both the lens and ring intact."""
    scene = bpy.context.scene
    base = previous.options if previous else {}
    angle = cmd.get("angle") or params.get("angle") or base.get("angle", "iso")
    if angle not in (*view.DIRECTIONS, "camera"):
        raise ValueError("Unknown inspection angle.")
    selection = base.get("selection", {})
    if cmd.get("name") or "selection" in params:
        selection = targets(cmd, params)
    elif angle == "camera" and not sheet:
        selection = {}
    frozen = base.get("lens")
    if (sheet or angle != base.get("angle") or selection != base.get("selection")
            or any(k in params for k in ("pan", "orbit", "zoom")) or params.get("refit") is True):
        frozen = None
    if "lens" in params and params["lens"] is not None:
        if sheet:
            raise ValueError("A fixed lens is for a single angle.")
        frozen = lens(params["lens"])
        angle = frozen["angle"]
    camera = angle == "camera" and not sheet
    shading = params.get("shading", base.get("shading", "solid"))
    if shading == "rendered":
        shading = "lit"
    if shading not in ("solid", "textured", "lit"):
        raise ValueError("Choose solid, textured or lit shading.")
    if camera:
        shading = "lit"
        if selection or any(k in params for k in ("pan", "orbit", "zoom")):
            raise ValueError("Use an orthographic angle to frame a selection, pan, orbit or zoom.")
    size = 256 if streaming else 1024 if camera else 384
    maximum = 1024 if streaming else 2048
    if not bpy.app.background and streaming:
        maximum = 384
    size = number(params.get("resolution", base.get("resolution", size)), "resolution", 64, maximum, True)
    denoise = params.get("denoise", base.get("denoise", True))
    loop = params.get("loop", base.get("loop", False))
    if isinstance(loop, list) and len(loop) == 2:
        params = dict(params, start=loop[0], end=loop[1])
        loop = True
    if type(denoise) != bool or type(loop) != bool:
        raise ValueError("Use true or false for denoise and loop, or [start, end] for loop.")
    first = number(params.get("start", base.get("start", scene.frame_start)),
                   "start", scene.frame_start, scene.frame_end, True)
    end = number(params.get("end", base.get("end", scene.frame_end)), "end", first, scene.frame_end, True)
    frame = cmd.get("frame")
    if frame is None:
        frame = params.get("frame", base.get("frame"))
    if frame is None and loop:
        frame = first
    if loop and "frame" not in params and cmd.get("frame") is None and not first <= frame <= end:
        frame = first
    if frame is not None:
        number(frame, "frame", first if loop else scene.frame_start, end if loop else scene.frame_end, True)
    if not bpy.app.background and (loop or frame not in (None, scene.frame_current) or shading != "solid"):
        raise ValueError("Use a background Blender session for playback, independent frame sampling or Cycles.")
    return dict(angle=angle, selection=selection, lens=frozen, resolution=size, shading=shading,
                frame=frame, loop=loop, start=first, end=end, denoise=denoise,
                monitor=params.get("monitor", base.get("monitor", False)),
                samples=number(params.get("samples", base.get("samples", 2 if streaming else 12)),
                               "samples", 1, 64, True),
                timeLimit=2 if streaming else 5 if sheet else 15,
                fps=number(params.get("fps", base.get("fps", 4)), "fps", .1, 12),
                step=number(params.get("step", base.get("step", 1)), "step", 1, 10000, True),
                pan=vector(params.get("pan", base.get("pan", [0, 0])), "pan", 10),
                orbit=vector(params.get("orbit", base.get("orbit", [0, 0])), "orbit", 3600),
                zoom=number(params.get("zoom", base.get("zoom", 1)), "zoom", .02, 100))


class Stream:
    def __init__(self, options):
        global _generation
        _generation += 1
        self.generation = _generation
        self.options = options
        self.targets = identities(options["selection"])
        self.buffer = deque()
        self.active = True
        self.error = None
        self.sequence = 0
        self.due = 0.

    def sample(self, folder):
        options = self.options
        if self.buffer and options["loop"]:
            frame = options["frame"] + options["step"]
            options = dict(options, frame=frame if frame <= options["end"] else options["start"])
        started = time.monotonic()
        pixels, info = view.draw(folder, options, [options["angle"]])
        # Keep the original world-space framing through motion and edits.
        self.options = dict(options, lens=info.get("lens"),
                            frame=info["frame"] if bpy.app.background else None)
        self.sequence += 1
        self.buffer.append((pixels, dict(info, sequence=self.sequence, sampledAt=time.time())))
        while len(self.buffer) > MAX_FRAMES or sum(p.nbytes for p, _ in self.buffer) > RING_BYTES:
            self.buffer.popleft()
        # Slow renders skip missed deadlines. Give the mailbox time between
        # expensive renders even on an otherwise idle background connection.
        self.due = max(started + 1 / options["fps"], time.monotonic() + (.25 if options["shading"] != "solid" else 0))

    def read(self, count):
        samples = list(self.buffer)[-count:]
        options = self.options
        pixels = view.sheet([image for image, _ in samples], len(samples))
        info = dict(samples[-1][1], active=self.active, generation=self.generation,
                    buffered=len(self.buffer), frames=[s["frame"] for _, s in samples],
                    timestamps=[s["sampledAt"] for _, s in samples],
                    resolution=options["resolution"], fps=options["fps"], loop=options["loop"],
                    start=options["start"], end=options["end"], step=options["step"],
                    pan=options["pan"], orbit=options["orbit"], zoom=options["zoom"])
        if self.error:
            info["streamError"] = self.error
        return pixels, info


def tick(folder):
    """Do at most one due sample per tick, rotating even if an actor fails."""
    if not _streams:
        return
    session(folder)
    if bpy.context.window_manager.is_interface_locked:
        return
    now = time.monotonic()
    for actor, current in list(_streams.items()):
        if not current.active or current.due > now:
            continue
        _streams.move_to_end(actor)
        try:
            current.sample(folder)
            if _following == actor:
                direct(actor, current.options, current.buffer[-1][1], follow=True)
        except Exception as exc:
            # The last good frame stays readable, explicitly marked stale.
            current.active = False
            current.error = str(exc)
        return


def observe(folder, cmd):
    """Publish one requested image. Ordinary views never move an actor's stream."""
    session(folder)
    actor = cmd.get("actor", "You")
    if not isinstance(actor, str) or not actor:
        raise ValueError("Missing Studio actor.")
    params = cmd.get("params") or {}
    if not isinstance(params, dict):
        raise ValueError("Expected viewport settings.")
    streaming = cmd.get("op") == "stream"
    action = params.get("action", "read" if streaming else "view")
    if cmd.get("op") == "reference":
        action = "view"
    current = _streams.get(actor) if streaming else None
    if streaming and action in ("read", "stop"):
        if not current:
            if action == "stop":
                return dict(actor=actor, action=action, active=False, image=False)
            raise ValueError("Start your viewport stream before reading it.")
        if not current.buffer:
            if action == "stop":
                current.active = False
                return dict(actor=actor, action=action, active=False, image=False)
            if not current.active:
                raise ValueError(current.error or "Start your viewport stream before reading it.")
            current.sample(folder)
        count = params.get("count", params.get("strip", 1))
        if type(count) == bool:
            count = MAX_FRAMES if count else 1
        pixels, info = current.read(number(count, "count", 1, MAX_FRAMES, True))
        # Run diagnostics on the observed window at read time. Slow meshes
        # never throttle the stream while no agent is requesting results.
        monitor = params.get("monitor", current.options["monitor"])
        if action == "read" and (monitor is True or isinstance(monitor, dict)):
            settings_for_check = dict(monitor) if isinstance(monitor, dict) else {}
            settings_for_check["frames"] = sorted({s["frame"] for _, s in current.buffer})
            label = settings_for_check.pop("name", next(iter(current.options["selection"]), None))
            try:
                report = analyze(folder, dict(name=label, params=settings_for_check))
                info["diagnostics"] = {k: report[k] for k in ("frames", "issues", "issueCount", "warnings")}
            except Exception as error:
                info["diagnosticError"] = str(error)
        if action == "stop":
            current.active = info["active"] = False
    elif streaming and action in ("start", "configure"):
        if not current and len(_streams) >= MAX_ACTORS:
            stale = next((key for key, value in _streams.items() if not value.active), None)
            if not stale:
                raise ValueError("Too many active viewport streams.")
            del _streams[stale]
        options = settings(cmd, params, current if action == "configure" else None, True, False)
        candidate = Stream(options)
        candidate.sample(folder)
        pixels, info = candidate.read(1)
        view.publish(folder, pixels)
        _streams[actor] = candidate
        _streams.move_to_end(actor)
        direct(actor, candidate.options, info, follow=True)
        return dict(info, actor=actor, action=action, image=True, width=pixels.shape[1], height=pixels.shape[0])
    elif action in ("view", "snapshot", "angles"):
        multi = action == "angles" or bool(params.get("angles"))
        options = settings(cmd, params, current, False, multi)
        angles = [options["angle"]]
        if multi:
            action = "angles"
            angles = params.get("angles", ANGLES)
            if angles is True:
                angles = ANGLES
            if (not isinstance(angles, list) or not 2 <= len(angles) <= 8 or
                    any(a not in tuple(view.DIRECTIONS) for a in angles)):
                raise ValueError("Choose 2–8 orthographic angles for a contact sheet.")
            options["resolution"] = min(options["resolution"], 2048 // math.ceil(math.sqrt(len(angles))))
        pixels, info = view.draw(folder, options, angles)
    else:
        raise ValueError("Choose stream start, configure, read, stop, snapshot or angles.")
    view.publish(folder, pixels)
    direct(actor, current.options if action in ("read", "stop") else options, info,
           follow=action == "read" and current.active)
    return dict(info, actor=actor, action=action, image=True, width=pixels.shape[1], height=pixels.shape[0])
