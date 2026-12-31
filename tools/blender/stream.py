"""One private viewport per Studio actor. Driven only by the Blender bridge timer."""
import math
import time
from collections import OrderedDict, deque, namedtuple
from copy import deepcopy
from uuid import uuid4

import bpy

analyze = None
view = None  # Injected by bridge.helper, never imported from the user's Python path.
_streams = OrderedDict()
_cameras = {}  # Per actor, None is the last published view and strings are saved sets.
_picks = {}    # Only pixels from the actor's most recent published observation.
_Published = namedtuple("_Published", "pixels tiles options metadata")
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
    _cameras.clear()
    _picks.clear()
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


def _views(options):
    return options.get("views") or [options]


def _bindings(options):
    return [identities(tile["selection"]) for tile in _views(options)]


def _rebind(options, bindings):
    for tile, expected in zip(_views(options), bindings):
        tile["selection"] = rebind(expected, tile["selection"])
    if "views" in options:
        options["selection"] = options["views"][0]["selection"]


class _Camera:
    """Store no Blender references. A missing target can return on rollback."""

    def __init__(self, options):
        self.options = options
        self.targets = _bindings(options)
        self.error = None

    def refresh(self):
        try:
            _rebind(self.options, self.targets)
            self.error = None
        except ValueError as exc:
            self.error = str(exc)


def invalidate(folder, actor=None, report=None):
    """Keep private framing across a logical edit. No sample predates the edit."""
    global _session
    scene = bpy.context.scene
    _session = (str(folder), *_current_scene())
    # Only the new after image belongs to the edited scene.
    latest = _picks.get(actor)
    _picks.clear()
    if latest and report and report.get("viewIds") == list(latest.tiles):
        _picks[actor] = latest
    for cameras in _cameras.values():
        for camera in set(cameras.values()):
            camera.refresh()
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


def feedback(actor, request=None):
    """Return a detached camera for an edit or the observer's two snapshots."""
    default = None
    if isinstance(actor, dict):
        actor, default = actor["id"], actor["view"]
    if request is not None and not isinstance(request, dict):
        raise ValueError("Choose a feedback set or shading.")
    request = request or {}
    name = request.get("set")
    if name is not None and (not isinstance(name, str) or not name):
        raise ValueError("Choose a named view set.")
    if default is None or (name is not None and default.get("set") != name):
        saved = _cameras.get(actor, {}).get(name)
        if saved and not saved.error:
            default = saved.options
        elif name is not None:
            raise ValueError(saved.error if saved else f"No private view set named {name!r}.")
        else:
            current = _streams.get(actor)
            if current and current.active:
                default = current.options
    options = deepcopy(default)
    if "shading" in request:
        shading = request["shading"]
        if shading not in ("solid", "lit"):
            raise ValueError("Choose solid or lit feedback.")
        options = options or {}
        for tile in _views(options):
            tile["shading"] = shading
        options["shading"] = shading
    return options


def _current_scene():
    return (bpy.context.scene.session_uid, bpy.context.view_layer.as_pointer())


def rendered(actor, view_id):
    """Resolve a published orthographic tile only in the scene that drew it."""
    batch = _picks.get(actor)
    if not batch or view_id not in batch.tiles or not _session or _session[1:] != _current_scene():
        raise ValueError("View is stale or unavailable. Request a fresh private view.")
    options, pixels = batch.tiles[view_id]
    # Picking overlays copy only when painting. A ray cast can borrow the tile.
    image = pixels.view()
    image.flags.writeable = False
    return deepcopy(options), image


def _freeze(options, info):
    """Use the evaluated frame and world-space lens, including the actual orbit."""
    options["frame"] = info["frame"]
    if info.get("lens"):
        lens = info["lens"]
        options.update(lens=lens, angle=lens["angle"], orbit=lens["orbit"])
    if "lights" in info:
        options["lights"] = info["lights"]
    return options


def _tile_info(tile, index, columns, size):
    row, col = divmod(index, columns)
    width = min(size, tile["resolution"])
    margin = (size - width) // 2
    return dict(name=tile.get("name"), angle=tile["angle"], lens=tile["lens"],
                selection=list(tile["selection"]), lights=tile.get("lights"), frame=tile["frame"],
                shading=tile["shading"], resolution=tile["resolution"], samples=tile.get("samples"),
                denoise=tile.get("denoise"), x=col*size + margin, y=row*size + margin,
                width=width, height=width)


def _feedback_info(options):
    """Describe the cameras alone. Published pixel handles expire at the edit."""
    info = {k: options[k] for k in ("lens", "frame", "shading", "lights", "set") if k in options}
    if "views" in options:
        tiles = options["views"]
        columns = math.ceil(math.sqrt(len(tiles)))
        size = max(tile["resolution"] for tile in tiles)
        info.update(angles=[tile["angle"] for tile in tiles], lenses=[tile["lens"] for tile in tiles],
                    columns=columns, tileResolution=size,
                    views=[_tile_info(tile, i, columns, size) for i, tile in enumerate(tiles)])
    return info


def _cached(folder, actor, options):
    """Only the current headless observation can stand in for a fresh render."""
    last = _picks.get(actor)
    if (bpy.app.background and last and _session == (str(folder), *_current_scene())
            and options == last.options):
        return last


def _draw_views(folder, options):
    """Render each private camera in its own frame and compose one sheet."""
    if "views" not in options:
        pixels, info = view.draw(folder, options, [options["angle"]])
        _freeze(options, info)
        return pixels, info

    images = []
    for tile in options["views"]:
        pixels, meta = view.draw(folder, tile, [tile["angle"]])
        _freeze(tile, meta)
        if not images:
            info = meta.copy()
        images.append(pixels)
    options.update(options["views"][0])
    info.update(_feedback_info(options))
    return view.sheet(images, info["columns"]), info


def draw_feedback(folder, options):
    """Draw on an observer copy. Only names, not Blender IDs, cross processes."""
    objects = bpy.context.view_layer.objects
    for tile in _views(options):
        tile["selection"] = {name: objects[name].session_uid for name in tile["selection"]}
    return _draw_views(folder, options)


def publish_feedback(folder, actor, options, pixels, phase, report, metadata=None):
    view.publish(folder, pixels, phase + ".png")
    report.update(_feedback_info(options))
    report[phase] = True
    if phase == "after" and actor:
        _remember(actor, options, pixels, report, activate=False, metadata=metadata)


class Comparison:
    """One Live Edit transaction. Never update the actor's stream or camera."""

    def __init__(self, folder, items, camera, actor=None):
        self.folder = folder
        self.actor = actor
        self.options = dict(selection={i["name"]: i["uid"] for i in items if i.get("name")},
                            resolution=512, samples=4, denoise=True, angle="iso",
                            shading="textured" if any(i.get("tool") == "shader" for i in items) else "solid")
        self.automatic = not camera or camera.keys() == {"shading"}
        if camera:
            self.options.update(camera)
        if self.automatic:
            self.options["frame"] = target_frame(items)
            angle = items[-1].get("angle")
            if angle in view.DIRECTIONS:
                self.options["angle"] = angle
        self.targets = _bindings(self.options)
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
        options = deepcopy(self.options)
        if self.automatic and self.bounds:
            options["lens"] = view.comparison_pose(self.bounds, options["angle"])[0]
        return dict(id=actor, view=options)

    def _pixels(self, phase):
        if phase == "before":
            last = _cached(self.folder, self.actor, self.options)
            if last:
                return last.pixels, last.metadata
        return _draw_views(self.folder, self.options)

    def capture(self, phase, report):
        try:
            if phase == "after":
                _rebind(self.options, self.targets)
            if self.automatic and self.options["shading"] == "solid":
                # Detached data lets both images use the union of the original
                # and edited geometry without changing the user's timeline.
                with view.at_frame(self.options.get("frame")):
                    self.surfaces[phase] = view.geometry(view.meshes(self.options["selection"]))
            else:
                pixels, metadata = self._pixels(phase)
                publish_feedback(self.folder, self.actor, self.options, pixels, phase, report, metadata)
        except Exception as exc:
            # A failed preview must neither abort the edit nor substitute a
            # differently framed or lit camera for one side of a comparison.
            report[phase + "Error"] = str(exc)
        if phase == "after" and self.surfaces:
            self.render_pair(report)
            self.surfaces.clear()

    def render_pair(self, report):
        try:
            pose = view.comparison_pose([surface[1] for surface in self.surfaces.values()], self.options["angle"])
            frame = self.options.get("frame")
            self.options.update(lens=pose[0], frame=bpy.context.scene.frame_current if frame is None else frame)
        except Exception as exc:
            report["previewError"] = str(exc)
            return
        for phase, surface in self.surfaces.items():
            try:
                pixels = view.solid(surface, pose, self.options["resolution"])
                publish_feedback(self.folder, self.actor, self.options, pixels, phase, report)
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
    for cache in (_streams, _cameras, _picks):
        for actor in list(cache):
            if actor != "You" and actor not in actors:
                del cache[actor]
    if director_view and director_view["actor"] not in actors:
        director_view = _following = None


def session(folder):
    global _session
    key = (str(folder), *_current_scene())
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
    if params.get("lens") is not None:
        frozen = lens(params["lens"])
        angle = cmd.get("angle") or params.get("angle") or frozen["angle"]
        frozen["angle"] = angle
        if "orbit" in params:
            frozen["orbit"] = vector(params["orbit"], "orbit", 3600)
    camera = angle == "camera" and not sheet
    shading = params.get("shading", base.get("shading", "solid"))
    if shading == "rendered":
        shading = "lit"
    if shading not in ("solid", "textured", "lit"):
        raise ValueError("Choose solid, textured or lit shading.")
    if camera:
        frozen = None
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
    elif frame is None and bpy.app.background and scene.frame_subframe:
        # Saved lenses and picks use integer frames even on a fractional playhead.
        frame = scene.frame_current
    if loop and "frame" not in params and cmd.get("frame") is None and not first <= frame <= end:
        frame = first
    if frame is not None:
        number(frame, "frame", first if loop else scene.frame_start, end if loop else scene.frame_end, True)
    if not bpy.app.background and (loop or frame not in (None, scene.frame_current) or shading != "solid"):
        raise ValueError("Use a background Blender session for playback, independent frame sampling or Cycles.")
    sources = params.get("lights", base.get("lights"))
    if sources is not None:
        sources = [obj.name for obj in view.lights(sources)]
    return dict(angle=angle, selection=selection, lens=frozen, resolution=size, shading=shading,
                frame=frame, loop=loop, start=first, end=end, denoise=denoise, lights=sources,
                monitor=params.get("monitor", base.get("monitor", False)),
                samples=number(params.get("samples", base.get("samples", 2 if streaming else 12)),
                               "samples", 1, 64, True),
                timeLimit=2 if streaming else 5 if sheet else 15,
                fps=number(params.get("fps", base.get("fps", 4)), "fps", .1, 12),
                step=number(params.get("step", base.get("step", 1)), "step", 1, 10000, True),
                pan=vector(params.get("pan", base.get("pan", [0, 0])), "pan", 10),
                orbit=vector(params.get("orbit", base.get("orbit", [0, 0])), "orbit", 3600),
                zoom=number(params.get("zoom", base.get("zoom", 1)), "zoom", .02, 100))


def _named(actor, cmd, params):
    name = params.get("set")
    if not isinstance(name, str) or not name.strip():
        raise ValueError("Give the private view set a name.")
    if "views" not in params:
        return feedback(actor, {"set": name})
    specs = params["views"]
    if not isinstance(specs, list) or not 1 <= len(specs) <= 8:
        raise ValueError("Choose 1–8 named orthographic views.")
    maximum = 2048 // math.ceil(math.sqrt(len(specs)))
    tiles = []
    for spec in specs:
        if not isinstance(spec, dict) or not isinstance(spec.get("name"), str) or not spec["name"].strip():
            raise ValueError("Give each view a name.")
        # A tile's name labels the camera. Only the command name is an object.
        local = dict(cmd, angle=spec.get("angle", cmd.get("angle")), frame=spec.get("frame", cmd.get("frame")))
        values = dict(params, **spec)
        if "orbit" in values and not values.get("lens") and not values.get("angle"):
            values["angle"] = "front"
        tile = settings(local, values, None, False, True)
        if tile["angle"] == "camera":
            raise ValueError("Named sets use orthographic views.")
        tile.update(name=spec["name"], resolution=min(maximum, tile["resolution"]))
        tiles.append(tile)
    return dict(tiles[0], views=tiles, set=name)


def _remember(actor, options, pixels, info, source=None, *, activate=True, metadata=None):
    """Commit cameras and pick handles only after a successful publication."""
    if source:
        samples = list(source.buffer)[-len(info["frames"]):]
        tiles = [_freeze(source.options.copy(), sample) for _, sample in samples]
        options = tiles[-1]  # For a playback strip, compare at the last observed time.
        columns = len(tiles)
    elif "views" in options:
        tiles = options["views"]
        columns = info["columns"]
    elif "lenses" in info:
        tiles = [_freeze(options.copy(), dict(info, lens=lens)) for lens in info["lenses"]]
        options = dict(tiles[0], views=tiles)
        columns = info["columns"]
    else:
        tiles = [_freeze(options, info)]
        columns = 1

    # An edit's shading override must not overwrite a saved camera.
    if activate:
        cameras = _cameras.setdefault(actor, {})
        cameras[None] = _Camera(options)
        if "set" in options:
            cameras[options["set"]] = cameras[None]
            metadata = info.copy()  # Save projection details before assigning fresh handles.
    if not tiles[0].get("lens"):
        _picks.pop(actor, None)
        return  # The scene camera has no orthographic picking lens.
    picks = {}
    size = pixels.shape[1] // columns
    details = []
    for i, tile in enumerate(tiles):
        detail = _tile_info(tile, i, columns, size)
        if source:
            image = samples[i][0]  # Preserve full resolution even for a reduced strip.
        else:
            x, y, side = detail["x"], detail["y"], tile["resolution"]
            image = pixels[y:y+side, x:x+side, :3 if tile["shading"] == "solid" else 4]
        handle = uuid4().hex
        picks[handle] = (tile, image)
        detail["viewId"] = handle
        details.append(detail)
    # Share the original NumPy backing with the tiles. For a playback strip
    # the comparison camera is only the last observed sample.
    _picks[actor] = _Published(samples[-1][0] if source else pixels, picks, options, metadata)
    info["viewIds"] = list(picks)
    if len(tiles) == 1:
        info.update(viewId=details[0]["viewId"], resolution=size)
    if len(tiles) > 1 or "views" in options:
        info.update(views=details, columns=columns, tileResolution=size)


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
        _remember(actor, options, pixels, info, candidate)
        _streams[actor] = candidate
        _streams.move_to_end(actor)
        direct(actor, candidate.options, info, follow=True)
        return dict(info, actor=actor, action=action, image=True, width=pixels.shape[1], height=pixels.shape[0])
    elif action in ("view", "snapshot", "angles") and ("set" in params or "views" in params):
        options = _named(actor, cmd, params)
        last = _cached(folder, actor, options)
        if last and last.metadata:
            pixels, info = last.pixels, last.metadata.copy()
        else:
            pixels, info = _draw_views(folder, options)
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
    source = current if action in ("read", "stop") else None
    if source:
        options = source.options
    if cmd.get("op") != "reference":
        _remember(actor, options, pixels, info, source)
    direct(actor, options, info, follow=action == "read" and current.active)
    return dict(info, actor=actor, action=action, image=True, width=pixels.shape[1], height=pixels.shape[0])
