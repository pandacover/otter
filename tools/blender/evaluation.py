"""Bounded, deterministic visual fitting against another mesh at the current frame.

Trial transforms only resample depth maps. Cast fresh rays for the winning
candidate, and again on the evaluated Blender result before accepting a write.
"""
import base64
import hashlib
import time

import bpy
import numpy as np
from mathutils import Vector
from mathutils.bvhtree import BVHTree

view = None  # The session injects the bundled PNG writer.
SIZE = 112
MIN_GAIN = .005
PIXELS = np.arange(SIZE)
MID = (SIZE - 1) / 2
# Screen horizontal, vertical, depth, direction toward viewer.
VIEWS = (("Front", 0, 2, 1, -1), ("Side", 1, 2, 0, 1), ("Top", 0, 1, 2, 1))


def check_time(deadline):
    if time.monotonic() > deadline:
        raise ValueError("Visual check exceeded its time budget. Choose simpler meshes.")


class Surface:
    def __init__(self, obj):
        if not obj or obj.type != "MESH" or not obj.visible_get():
            raise ValueError("Choose two different visible meshes.")
        evaluated = obj.evaluated_get(bpy.context.evaluated_depsgraph_get())
        mesh = evaluated.data
        if not (0 < len(mesh.vertices) <= 120000 and 0 < len(mesh.loop_triangles) <= 180000):
            raise ValueError("Use meshes with up to 120,000 vertices and 180,000 triangles each.")
        points = np.empty((len(mesh.vertices), 3), dtype=np.float32)
        faces = np.empty((len(mesh.loop_triangles), 3), dtype=np.int32)
        mesh.vertices.foreach_get("co", points.ravel())
        mesh.loop_triangles.foreach_get("vertices", faces.ravel())
        matrix = np.ascontiguousarray(evaluated.matrix_world, dtype=np.float32)
        points = points @ matrix[:3, :3].T + matrix[:3, 3]
        if not np.isfinite(matrix).all() or not np.isfinite(points).all():
            raise ValueError("Invalid evaluated vertex coordinates.")
        self.low = points.min(axis=0).astype(float)
        self.high = points.max(axis=0).astype(float)
        self.center = (self.high + self.low) * .5
        self.extent = self.high - self.low
        self.pivot = matrix[:3, 3].astype(float)
        digest = hashlib.sha256(repr((obj.session_uid, obj.name, len(points))).encode())
        digest.update(matrix)
        digest.update(points)
        digest.update(faces)
        self.signature = digest.hexdigest()
        self.tree = BVHTree.FromPolygons(points, faces, all_triangles=True)


class Projection:
    def __init__(self, axes, src, ref, move, scale, deadline):
        self.name, self.x, self.y, self.z, self.sign = axes
        self.pivot = src.pivot
        # Every legal trial fits in this fixed camera, so disappearing over
        # an image edge cannot improve the objective.
        pad = move + (.25 * np.maximum(abs(src.low-src.pivot), abs(src.high-src.pivot)) if scale else 0)
        low = np.minimum(src.low - pad, ref.low)
        high = np.maximum(src.high + pad, ref.high)
        self.center = (high + low) * .5
        self.step = max((high-low)[self.x], (high-low)[self.y], 1e-6) / (SIZE-4)
        self.eye = self.center[self.z] + self.sign * max(max(high-low), 1.)
        self.reference = self.cast(ref, deadline)
        self.original = self.cast(src, deadline)

    def cast(self, surface, deadline, delta=None, factor=1.):
        x, y, z = self.x, self.y, self.z
        # Transform rays back into the original BVH to check a trial without
        # touching Blender. Scaling is always positive and uniform.
        shift = np.zeros(3) if delta is None else self.pivot*(1-factor) + delta
        entry = (self.center - shift) / factor
        entry[z] = (self.eye - shift[z]) / factor
        step = self.step/factor
        start = Vector(entry)
        ray = Vector()
        ray[z] = -self.sign
        left = entry[x] - MID*step
        top = entry[y] + MID*step
        depths = np.full((SIZE, SIZE), -np.inf, dtype=np.float32)
        for row in range(SIZE):
            if row % 16 == 0:
                check_time(deadline)
            start[y] = top-row*step
            for col in range(SIZE):
                start[x] = left+col*step
                hit = surface.tree.ray_cast(start, ray)[0]
                if hit is not None:
                    depths[row, col] = self.sign * (hit[z]*factor + shift[z])
        return depths

    def estimate(self, delta, factor):
        shift = (1-factor)*(self.pivot-self.center) + delta

        def indices(axis, direction):
            offset = direction*shift[axis]/self.step
            return np.rint((PIXELS-MID-offset)/factor + MID).astype(int).clip(0, SIZE-1)
        # The border is always empty. Out-of-range samples clip to it.
        sample = self.original[np.ix_(indices(self.y, -1), indices(self.x, 1))]
        return sample*factor + self.sign*((1-factor)*self.pivot[self.z] + delta[self.z])

    def measure(self, depths, match, images=False):
        src, ref = np.isfinite(depths), np.isfinite(self.reference)
        good = src & ref if match else src & (depths > self.reference)
        total = np.count_nonzero(src | ref if match else src)
        if not images:
            return float(np.count_nonzero(good) / total) if total else None
        pixels = np.empty((SIZE, SIZE, 3), dtype=np.uint8)
        pixels[:] = (24, 28, 35)
        pixels[ref] = (96, 167, 231)
        pixels[src] = (245, 154, 91)
        pixels[good] = (111, 218, 177)
        rows = np.zeros((SIZE, SIZE*3+1), dtype=np.uint8)
        rows[:, 1:] = pixels.reshape(SIZE, -1)
        return base64.b64encode(view.png(SIZE, rows.tobytes())).decode("ascii")


def average(scores):
    values = [v for v in scores if v is not None]
    return sum(values)/len(values) if values else 0.


def search(cameras, src, ref, match, move, scale, deadline):
    best = (0., 0.)
    winner = (np.zeros(3), 1.)
    trials = 0

    def consider(offset, factor):
        nonlocal best, winner, trials
        check_time(deadline)
        length = float(np.linalg.norm(offset))
        if length > move:
            offset = offset * (move/length)
        factor = max(.75, min(1.25, factor))
        scores = [cam.measure(cam.estimate(offset, factor), match) for cam in cameras]
        # Prefer a smaller edit on plateaus, especially when revealing a prop.
        magnitude = min(length, move)/move + abs(1-factor)
        key = (average(scores), -magnitude)
        if key > best:
            best, winner = key, (offset, factor)
        trials += 1

    consider(*winner)
    seed = None
    if match:
        factor = 1.
        if scale:
            axes = src.extent >= 1e-7
            factor = float(np.clip(np.median(ref.extent[axes]/src.extent[axes]), .75, 1.25))
        offset = ref.center - src.center - (factor-1)*(src.center-src.pivot)
        if np.linalg.norm(offset) <= move:
            seed = (offset, factor)
        consider(offset, factor)
    # Coarse to fine local search. Sample the axes independently so the
    # optimizer can reach a diagonal without testing a cubic grid.
    for level in range(7):
        step = .5**level
        for axis in np.identity(3):
            delta, factor = winner
            for direction in (-1, 1):
                consider(delta + axis * (direction*move*step), factor)
        if scale:
            delta, factor = winner
            for direction in (-1, 1):
                consider(delta, factor + direction*.25*step)
    return winner, seed, trials


def restrictions(obj, scale):
    if (not obj.is_editable or obj.library or obj.override_library or obj.parent or obj.children
            or obj.constraints or obj.animation_data or obj.rigid_body or any(obj.lock_location)
            or (scale and any(obj.lock_scale))):
        return "Apply needs a local, unlocked, static mesh without parenting or constraints."
    return ""


def plan(obj, params):
    deadline = time.monotonic() + 8
    name = params.get("target")
    other = bpy.context.view_layer.objects.get(name) if isinstance(name, str) else None
    match = params.get("goal") == "match"
    scale = params.get("scale", False)
    if (not other or obj == other or params.get("goal") not in ("match", "reveal")
            or type(scale) is not bool or (scale and not match)):
        raise ValueError("Choose a different mesh and a goal. Only silhouette matching allows scale.")
    src, ref = Surface(obj), Surface(other)
    move = params.get("maxMove")
    if move is None:
        move = min(10000., max(1e-5, float(src.extent.max())*.5,
                               float(np.linalg.norm(ref.center-src.center)) if match else 0.))
    if type(move) not in (float, int) or not 0 < move <= 10000:
        raise ValueError("Choose a positive movement limit of at most 10,000 scene units.")
    if min(max(src.extent), max(ref.extent)) < 1e-7:
        raise ValueError("Choose two meshes with visible area.")
    cameras = [Projection(axes, src, ref, move, scale, deadline) for axes in VIEWS]
    for field in ("original", "reference"):
        if max(np.count_nonzero(np.isfinite(getattr(c, field))) for c in cameras) < 36:
            raise ValueError("A mesh is too small in the comparison. Reduce the movement limit or distance.")
    (delta, factor), seed, trials = search(cameras, src, ref, match, move, scale, deadline)
    before = [cam.measure(cam.original, match) for cam in cameras]

    def verify(offset, multiplier):
        depths = [cam.cast(src, deadline, offset, multiplier) for cam in cameras]
        return depths, [cam.measure(d, match) for cam, d in zip(cameras, depths)]

    depths, after = verify(delta, factor)
    # Pixel rounding during trials can favor a near miss over an exact fit.
    if seed and (factor != seed[1] or not np.array_equal(delta, seed[0])):
        aligned, scores = verify(*seed)
        if average(scores) > average(after):
            delta, factor = seed
            depths, after = aligned, scores
    frame = bpy.context.scene.frame_current_final
    token = hashlib.sha256(repr((src.signature, ref.signature, frame, match, scale, float(move),
                                 tuple(delta.tolist()), factor)).encode()).hexdigest()
    reason = restrictions(obj, scale)
    if average(after) < average(before) + MIN_GAIN:
        reason = "No verified improvement of at least half a percentage point within this limit."
    rows = []
    for cam, a, b, predicted in zip(cameras, before, after, depths):
        row = dict(angle=cam.name, before=a, after=b)
        if params.get("images") is True:
            row.update(original=cam.measure(cam.original, match, True),
                       candidate=cam.measure(predicted, match, True))
        rows.append(row)
    result = dict(token=token, frame=frame, maxMove=move, trials=trials,
                  before=average(before), after=average(after), views=rows,
                  delta=delta.tolist(), factor=factor, reason=reason)
    return result, cameras, other, ref.signature, deadline


def inspect(obj, params):
    return plan(obj, params)[0]


def apply(obj, params):
    if params.get("action") != "correct":
        raise ValueError("Choose the correct action to apply a reviewed fit.")
    report, cameras, other, signature, deadline = plan(obj, params)
    if report["token"] != params.get("token"):
        raise ValueError("Visual input changed. Evaluate both meshes again.")
    if report["reason"]:
        raise ValueError(report["reason"])
    location, scale = obj.location.copy(), obj.scale.copy()
    try:
        obj.location = location + Vector(report["delta"])
        if report["factor"] != 1:
            obj.scale = scale * report["factor"]
        bpy.context.view_layer.update()
        if Surface(other).signature != signature:
            raise ValueError("The reference moved with this object. Correction reverted.")
        current = Surface(obj)
        scores = [c.measure(c.cast(current, deadline), params["goal"] == "match") for c in cameras]
        if average(scores) < max(report["before"] + MIN_GAIN, report["after"] - MIN_GAIN):
            raise ValueError("The actual improvement fell short of the preview. Correction reverted.")
    except Exception:
        obj.location = location
        if report["factor"] != 1:
            obj.scale = scale
        bpy.context.view_layer.update()
        raise
