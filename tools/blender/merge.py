"""Three-way merge of the editable, static channels of named Blender objects.

The source sidecars are plain values. No linked libraries, Python or object
references from another Blender session are imported into the working scene.
"""
import hashlib
import json
from collections import Counter, deque
from pathlib import Path

import bpy

edits = None  # Injected from the session's bundled helper.
MAX_BYTES = 8 * 1024**2
MAX_CHANGES = 512


def snapshot():
    objects = bpy.context.view_layer.objects
    names = Counter(o.name for o in objects)
    counts = Counter(o.data.session_uid for o in bpy.data.objects if o.type == "MESH")
    result = {}
    for obj in objects:
        if (names[obj.name] != 1 or not obj.is_editable or obj.library
                or obj.type not in ("MESH", "EMPTY", "LIGHT", "CAMERA", "ARMATURE")):
            continue
        # Blender session_uids change on reload. Ambiguous names, data swaps
        # and changes to the local coordinate system must not be guessed.
        identity = [obj.type, obj.data.name if obj.data else None]
        channels = {}
        if not obj.animation_data and not obj.constraints and not obj.parent:
            for kind, value in edits.transform(obj).items():
                if (not any(getattr(obj, "lock_" + kind))
                        and not (kind == "rotation" and obj.lock_rotations_4d and obj.lock_rotation_w)):
                    channels[kind] = list(value)
        mat = obj.active_material if obj.type == "MESH" else None
        if mat and not mat.animation_data and not (mat.node_tree and mat.node_tree.animation_data):
            surface = edits.surface(obj, counts)
            info = edits.material_info(obj, counts)
            if info["editable"] and info["users"] == 1:
                surface["color"] = info["color"]
            if surface:
                channels.update(surface)
                channels["material"] = mat.name
        result[obj.name] = dict(identity=identity, channels=channels)
    return result


def encode(value):
    return json.dumps(value, ensure_ascii=False, allow_nan=False, sort_keys=True,
                      separators=(",", ":")).encode("utf-8")


def save(path):
    # A large or unsupported scene still gets its full .blend checkpoint.
    try:
        data = encode(snapshot())
        if len(data) <= MAX_BYTES:
            temp = path.with_name("merge.part")
            temp.write_bytes(data)
            temp.replace(path.with_name("merge.json"))
    except Exception as error:
        print("Zero Studio: no merge data for this checkpoint:", error, flush=True)


def read(path):
    with Path(path).open("rb") as stream:
        data = stream.read(MAX_BYTES + 1)
    if len(data) > MAX_BYTES:
        raise ValueError("Checkpoint merge data is too large.")
    return json.loads(data)


def compare(base, current, incoming):
    changes = []
    skipped = set(base).symmetric_difference(incoming)
    for name in sorted(base.keys() & incoming.keys()):
        if (name not in current or
                not base[name]["identity"] == current[name]["identity"] == incoming[name]["identity"]):
            skipped.add(name)
            continue
        old, local, remote = (s[name]["channels"] for s in (base, current, incoming))
        for kind in (*edits.channels, "color", *edits.surface_channels):
            if kind not in old and kind not in remote:
                continue
            if (kind not in old or kind not in remote or kind not in local
                    or (kind not in edits.channels and
                        not old.get("material") == local.get("material") == remote.get("material"))):
                skipped.add(name)
                continue
            if remote[kind] == old[kind] or local[kind] == remote[kind]:
                continue
            changes.append(dict(name=name, kind=kind, base=old[kind], current=local[kind],
                                incoming=remote[kind], conflict=local[kind] != old[kind]))
            if len(changes) > MAX_CHANGES:
                raise ValueError("More than 512 changes. Merge a smaller branch.")
    return dict(changes=changes, skipped=len(skipped))


def plan(cmd):
    if not bpy.app.background:
        raise ValueError("Merge requires background Blender.")
    base, incoming = read(cmd["basePath"]), read(cmd["incomingPath"])
    current = snapshot()
    result = compare(base, current, incoming)
    result["token"] = hashlib.sha256(encode([cmd["ticket"], current, result])).hexdigest()
    return result


def apply(cmd):
    preview = plan(cmd)
    if preview["token"] != cmd.get("token"):
        raise ValueError("The scene changed. Review the merge again.")
    rows, choices = preview["changes"], cmd.get("choices")
    if (not isinstance(choices, str) or len(choices) != len(rows)
            or "i" not in choices or set(choices) - {"i", "c"}):
        raise ValueError("Resolve every conflict and choose at least one incoming change.")
    # Keep the whole transaction available for rollback even when it exceeds
    # the usual 64-entry selective undo window.
    history, edits.history = edits.history, deque()
    try:
        for i, (row, choice) in enumerate(zip(rows, choices)):
            if choice == "c":
                continue
            obj = bpy.context.view_layer.objects[row["name"]]
            edit = dict(kind=row["kind"], value=row["incoming"])
            edits.apply(dict(uid=obj.session_uid, name=obj.name, stamp=edits.stamp(obj),
                             id=f'{cmd["id"]}-{i}', actor="You", edit=edit), lambda _: None)
        bpy.context.view_layer.update()
        history.extend(edits.history)
    except Exception:
        for entry, *_ in reversed(edits.history):
            edits.undo({"changeId": entry["id"]})
        bpy.context.view_layer.update()
        raise
    finally:
        edits.history = history
