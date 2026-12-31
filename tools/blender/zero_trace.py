"""Optional world-space activity reporting. No access to Studio commands."""
from collections import deque
import hashlib
import json
import math
import os
from pathlib import Path
import time
import uuid

import bpy


class Recorder:
    def __init__(self, folder, ticket, actor="Blender"):
        self.folder = folder
        self.ticket = ticket
        self.actor = actor
        self.events = deque(maxlen=64)
        self.pending = False
        self.last = 0
        self.handler = None

    def emit(self, actor, name, phase, sample, before=None):
        if not sample or not self.ticket:
            return
        try:
            event = dict(sample, actor=actor, name=name, phase=phase, id=uuid.uuid4().hex,
                         at=int(time.time()*1000), frame=sample.get("frame", bpy.context.scene.frame_current))
            if (before and before["kind"] == sample["kind"]
                    and before["points"] != sample["points"]
                    and len(before["points"]) == len(sample["points"])):
                event["before"] = before["points"]
            # Encode each event once. Batch rapid explicit samples and keep the
            # final one even if a script ends before the next timer tick.
            self.events.append(json.dumps(event, allow_nan=False, separators=(",", ":")))
            self.pending = True
            if phase != "external" or time.monotonic() - self.last >= .05:
                self.flush()
        except Exception:
            return

    def flush(self):
        if not self.ticket or not self.pending:
            return
        try:
            temp = self.folder / (uuid.uuid4().hex + ".part")
            try:
                body = '{"ticket":' + json.dumps(self.ticket) + ',"events":[' + ",".join(self.events) + "]}"
                temp.write_text(body, encoding="utf-8")
                temp.replace(self.folder / "activity.json")
                self.pending = False
                self.last = time.monotonic()
            finally:
                temp.unlink(missing_ok=True)
        except Exception:
            # A lost reader or invalid sample cannot change the edit outcome.
            return

    def __call__(self, obj, points=None, *, kind="cursor", detail="Update", radius=None, bone=None):
        if not self.ticket:
            return
        if bone:
            pose = obj.pose.bones[bone]
            points = [obj.matrix_world @ p for p in (pose.head, pose.tail)]
            kind, detail = "bone", detail + " · " + bone
        elif points is None:
            points, kind = [obj.matrix_world.translation], "object"
        if kind not in ("cursor", "object", "bone", "vertex", "edge", "face", "brush"):
            raise ValueError("Unknown Studio marker")
        if not 1 <= len(points) <= 64 or any(len(p) != 3 for p in points):
            raise ValueError("Expected 1–64 XYZ points")
        coords = [list(map(float, p)) for p in points]
        if not all(math.isfinite(n) for p in coords for n in p):
            raise ValueError("Expected finite world coordinates")
        sample = dict(kind=kind, points=coords, detail=str(detail)[:100])
        if radius is not None and math.isfinite(radius) and radius > 0:
            sample["radius"] = float(radius)
        self.emit(self.actor, obj.name, "external", sample)

    def close(self):
        self.flush()
        self.ticket = None
        handlers = bpy.app.handlers.depsgraph_update_post
        if self.handler in handlers:
            handlers.remove(self.handler)


def attach():
    """Call from a script in a second Blender process on the same saved scene."""
    folder = Path(__file__).parent
    setup = json.loads((folder / "session.json").read_text(encoding="utf-8"))
    scene = bpy.context.scene
    source = hashlib.sha256(os.fsencode(bpy.data.filepath)).hexdigest()
    if source != setup["source"] or scene.name != setup["scene"]:
        raise ValueError("Open the same saved file and scene as Zero Studio.")
    trace = Recorder(folder, setup["ticket"], "Script")

    def changed(current, depsgraph):
        if current != scene or time.monotonic() - trace.last < .1:
            return
        for update in depsgraph.updates:
            if isinstance(update.id, bpy.types.Object) and (update.is_updated_transform or update.is_updated_geometry):
                trace(update.id.original, detail="Geometry" if update.is_updated_geometry else "Transform")
                return

    trace.handler = changed
    bpy.app.handlers.depsgraph_update_post.append(changed)
    return trace
