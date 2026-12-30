"""Evaluate private animation and Cycles requests off the interactive UI thread."""
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import time

import bpy


def write(path, data):
    part = path.with_suffix(".part")
    part.write_text(json.dumps(data), encoding="utf-8")
    part.replace(path)


class Observer:
    def __init__(self, folder):
        self.folder = folder
        self.process = None
        self.pending = None
        self.streams = set()
        self.dirty = True
        self.generation = 0

    def stop(self):
        # The only child we own here is a disposable, background renderer.
        if self.process and self.process.poll() is None:
            self.process.terminate()
        self.process = self.pending = None
        self.streams.clear()
        self.dirty = True

    def prune(self, actors):
        self.streams.intersection_update(actors | {"You"})
        if self.process:
            write(self.folder / "observer-members.json", list(actors))

    def needs_copy(self, cmd):
        op, params = cmd["op"], cmd.get("params") or {}
        if op in ("reference", "motion"):
            return True
        if op == "diagnose":
            return bool(cmd.get("frames"))
        if op not in ("stream", "view"):
            return False
        if op == "stream":
            # Cheap, current-frame streams follow the actual desktop scene
            # directly. Rendering and private playback use the background copy.
            if (cmd["actor"] in self.streams or params.get("resolution", 256) > 384
                    or params.get("monitor") or params.get("action") == "configure"):
                return True
        return (cmd.get("angle", params.get("angle")) == "camera"
                or params.get("shading", "solid") != "solid"
                or params.get("loop") or "frame" in cmd or "frame" in params)

    def submit(self, cmd, save_copy):
        folder = self.folder
        if self.process and self.process.poll() is not None:
            self.stop()
        if self.dirty or not self.process:
            self.generation += 1
            # Rotate paths so Blender never overwrites a loaded file.
            path = folder / f"observer-{self.generation % 2}.blend"
            path.unlink(missing_ok=True)
            save_copy(path)
            self.dirty = False
        if not self.process:
            self.process = subprocess.Popen([bpy.app.binary_path, "--background", "--factory-startup",
                "--disable-autoexec", "--threads", "2", "--python-exit-code", "1",
                "--python", __file__, "--", str(folder)], stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        write(folder / "observer.json", dict(cmd, generation=self.generation))
        self.pending = cmd, time.monotonic()

    def poll(self):
        cmd, started = self.pending
        path = self.folder / "observed.json"
        if path.is_file():
            reply = json.loads(path.read_text(encoding="utf-8"))
            path.unlink()
            if reply["id"] == cmd["id"]:
                self.pending = None
                if cmd["op"] == "stream" and not reply.get("error"):
                    if reply["result"].get("active"):
                        self.streams.add(cmd["actor"])
                    else:
                        self.streams.discard(cmd["actor"])
                return reply
        if self.process.poll() is not None or time.monotonic() - started > 270:
            self.stop()
            return dict(id=cmd["id"], error="Background observer stopped. Request a fresh view.")
        return None


def module(folder, name):
    spec = importlib.util.spec_from_file_location(name, folder / (name + ".py"))
    item = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(item)
    return item


def feedback(folder, stream, cmd):
    # Both renders run on the observer's private frame. Rebind by name because
    # Blender assigns new session IDs every time a snapshot is opened.
    options = stream.feedback(cmd["actor"]) or dict(
        selection=cmd["targets"], angle="iso", shading="textured", samples=4, resolution=512, denoise=True)
    targets = list(options["selection"])
    result = cmd["report"]
    for phase, file in (("before", "feedback-source.blend"), ("after", f"observer-{cmd['generation'] % 2}.blend")):
        if "FINISHED" not in bpy.ops.wm.open_mainfile(filepath=str(folder / file), load_ui=False, use_scripts=False):
            raise ValueError("Could not open a comparison snapshot.")
        objects = bpy.context.view_layer.objects
        options["selection"] = {name:objects[name].session_uid for name in targets if name in objects}
        pixels, meta = stream.view.draw(folder, options, [options["angle"]])
        stream.view.publish(folder, pixels)
        (folder / "view.png").replace(folder / f"{phase}.png")
        options["lens"] = meta.get("lens")
        result.update(frame=meta["frame"], shading=meta["shading"], lens=options["lens"])
        result[phase] = True
    return result


def background(folder):
    stream = module(folder, "stream")
    stream.view = module(folder, "view")
    stream.analyze = lambda folder, cmd: module(folder, "motion").analyze(folder, cmd)
    generation = None
    request = folder / "observer.json"
    members = folder / "observer-members.json"
    while (folder.exists() and not (folder / "stop").exists()
           and time.time() - (folder / "lease").stat().st_mtime < 90):
        if members.exists():
            stream.prune(set(json.loads(members.read_text(encoding="utf-8"))))
            members.unlink()
        if request.exists():
            cmd = json.loads(request.read_text(encoding="utf-8"))
            request.unlink()
            result, error = None, ""
            try:
                if cmd["op"] == "feedback":
                    generation = None
                    result = feedback(folder, stream, cmd)
                if generation != cmd["generation"]:
                    # A manual edit invalidated the copy. Rebind selections by
                    # original name because session_uids are process-local.
                    active = {actor: stream.feedback(actor) for actor in list(stream._streams)}
                    path = folder / f"observer-{cmd['generation'] % 2}.blend"
                    if cmd["op"] != "feedback" and "FINISHED" not in bpy.ops.wm.open_mainfile(filepath=str(path), load_ui=False, use_scripts=False):
                        raise ValueError("The background observer could not load this scene.")
                    generation = cmd["generation"]
                    stream.session(folder)
                    for actor, options in active.items():
                        if not options:
                            continue
                        selection = {name: bpy.context.view_layer.objects.get(name) for name in options["selection"]}
                        if any(obj is None for obj in selection.values()):
                            continue
                        options["selection"] = {name: obj.session_uid for name, obj in selection.items()}
                        source = stream.Stream(options)
                        try:
                            source.sample(folder)
                            stream._streams[actor] = source
                        except Exception:
                            continue
                if cmd.get("name"):
                    cmd["uid"] = bpy.context.view_layer.objects[cmd["name"]].session_uid
                if cmd["op"] == "feedback":
                    pass  # Ready after rebinding all active streams.
                elif cmd["op"] == "motion":
                    result = module(folder, "motion").analyze(folder, cmd)
                elif cmd["op"] == "diagnose":
                    result = stream.view.diagnose(cmd, bpy.context.view_layer.objects[cmd["name"]])
                else:
                    result = stream.observe(folder, cmd)
                    if cmd["op"] == "reference":
                        result = module(folder, "comparison").compare(folder, cmd)
            except Exception as exc:
                error = str(exc)
            write(folder / "observed.json", dict(id=cmd["id"], result=result, error=error))
        stream.tick(folder)
        time.sleep(.04)


if __name__ == "__main__":
    background(Path(sys.argv[sys.argv.index("--") + 1]))
