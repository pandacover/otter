"""Read-only motion diagnostics in Blender world space, including on observer copies."""
import importlib.util
import itertools
import math
from pathlib import Path
import re

import bpy
import numpy as np
from mathutils import Vector
from mathutils.bvhtree import BVHTree

COLORS = ("#64dcfc", "#ffbe63", "#92e494", "#d599ff", "#ff859f", "#71adff",
          "#bde265", "#ff935c", "#54ddbf", "#f8df85", "#9c9eff", "#fa9ed7")


def require(test, message):
    if not test:
        raise ValueError(message)


def frames_for(scene, p):
    frames = p.get("frames")
    if frames is None:
        start, end = p.get("start", scene.frame_start), p.get("end", scene.frame_end)
        require(type(start) is int and type(end) is int and
                scene.frame_start <= start <= end <= scene.frame_end, "Choose a range inside the scene.")
        if "step" in p:
            step = p["step"]
            require(type(step) is int and step > 0 and (end-start)//step < 120,
                    "Choose a positive step with at most 120 samples.")
            frames = list(range(start, end+1, step))
        else:
            count = min(end-start+1, 48)
            frames = [start + round(i*(end-start)/max(count-1, 1)) for i in range(count)]
    require(isinstance(frames, list) and 1 <= len(frames) <= 120 and
            all(type(f) is int and scene.frame_start <= f <= scene.frame_end for f in frames)
            and frames == sorted(set(frames)), "Use 1–120 increasing integer scene frames.")
    return frames


def names(values, limit, options, label):
    require(isinstance(values, list) and len(values) <= limit and
            all(isinstance(v, str) and v in options for v in values) and len(set(values)) == len(values),
            f"Choose up to {limit} distinct {label} by exact name.")
    return values


def joints(rig, p):
    pose = rig.pose.bones if rig else {}
    aliases = {}
    for b in pose:
        key = re.sub("[^a-z0-9]", "", b.name.lower())
        key = re.sub(r"^(mixamorig[0-9]*|jbip|def|bip[0-9]*)", "", key)
        aliases.setdefault(key, b.name)

    def pick(*words):
        return next((aliases[word] for word in words if word in aliases), None)

    def pair(*parts):
        found = []
        for side in ("left", "right"):
            hit = pick(*(word for part in parts for s in (side, side[0])
                         for word in (s+part, part+s)))
            if hit:
                found.append(hit)
        return found or list(filter(None, [pick(*parts)]))

    feet = names(p.get("feet", pair("foot", "ankle", "toe", "toebase")), 2, pose, "foot bones")
    hips = p.get("hips", pick("hips", "pelvis", "hip", "cog", "waist", "root"))
    require(hips is None or (isinstance(hips, str) and hips in pose), "Choose a valid hips bone.")
    default = [hips, *feet, *pair("hand", "wrist"), pick("head"), *pair("forearm", "lowerarm"),
               *pair("shin", "leg", "lowerleg")]
    selected = names(p.get("bones", []), len(COLORS), pose, "pose bones")
    if not selected and rig:
        selected = list(dict.fromkeys(filter(None, default))) or list(pose.keys())[:6]
    return selected, feet, hips


def targets(cmd, p, warnings):
    layer = bpy.context.view_layer.objects
    visible = {o.name: o for o in layer if o.visible_get()}
    meshes = {name: o for name, o in visible.items() if o.type == "MESH"}
    if cmd.get("name"):
        obj = visible.get(cmd["name"])
        require(obj and obj.session_uid == cmd.get("uid", obj.session_uid),
                "Object changed or hidden. Inspect again.")
    else:
        obj = layer.active
        if not obj or obj.name not in visible or obj.type not in ("ARMATURE", "MESH", "EMPTY"):
            obj = next((o for o in visible.values() if o.type == "ARMATURE"), None)
            obj = obj or next(iter(meshes.values()), None)
        require(obj, "Choose a visible object to track.")
    rig = obj if obj.type == "ARMATURE" else obj.find_armature() if obj.type == "MESH" else None
    if rig and rig.name not in visible:
        rig = None
    require(type(p.get("clipping", True)) is bool, "Clipping must be true or false.")
    if not p.get("clipping", True):
        return obj, rig, []
    other = p.get("other")
    require(not other or (isinstance(other, str) and other in meshes and other != obj.name),
            "Choose a distinct visible mesh as other.")
    if "meshes" in p:
        subjects = names(p["meshes"], 4, meshes, "visible meshes")
    elif obj.type == "MESH":
        subjects = [obj.name]
    else:
        subjects = [n for n, m in meshes.items() if n != other and
                    (m.parent == obj or (rig and m.find_armature() == rig))]
    if len(subjects) > 4:
        warnings.append("Clipping limited to the first four bound meshes. Set meshes to focus the check.")
        subjects = subjects[:4]
    if not subjects:
        warnings.append("No mesh to check for clipping. Specify meshes on the view layer.")
        return obj, rig, []
    if other:
        require(other not in subjects, "Exclude other from meshes.")
        pairs = [(s, other) for s in subjects]
    else:
        pairs = list(itertools.combinations_with_replacement(subjects, 2))
        if obj.type == "MESH" and "meshes" not in p:
            neighbors = [name for name in meshes if name != obj.name]
            if len(neighbors) > 4:
                warnings.append("Only the first four other meshes were checked. Set other for a specific pair.")
            pairs += [(obj.name, n) for n in neighbors[:4]]
    return obj, rig, [(meshes[a], meshes[b]) for a, b in pairs]


class Surface:
    """Use the evaluated, triangulated surface. No extra mesh datablocks or mode switch."""
    def __init__(self, obj, graph):
        mesh_obj = obj.evaluated_get(graph)
        mesh = mesh_obj.data
        count = len(mesh.loop_triangles)
        if not count or count > 400000 or len(mesh.vertices) > 300000:
            raise ValueError("empty or over 400k triangles / 300k vertices")
        xyz = np.empty((len(mesh.vertices), 3), np.float32)
        self.faces = np.empty((count, 3), np.int32)
        mesh.vertices.foreach_get("co", xyz.ravel())
        mesh.loop_triangles.foreach_get("vertices", self.faces.ravel())
        world = np.asarray(mesh_obj.matrix_world, np.float32)
        self.xyz = xyz @ world[:3, :3].T + world[:3, 3]
        if not np.isfinite(self.xyz).all():
            raise ValueError("non-finite coordinates")
        self.low, self.high = self.xyz.min(axis=0), self.xyz.max(axis=0)
        self.tree = None

    def crossings(self, other, limit):
        # BVH.overlap materializes every pair, potentially quadratic on a dense
        # self-intersection. Cast bounded triangle edges in each direction.
        if other.tree is None:
            other.tree = BVHTree.FromPolygons(other.xyz.tolist(), other.faces.tolist(), all_triangles=True)
        total = len(self.faces)*3
        ids = np.arange(total) if total <= limit else np.random.default_rng(0).choice(
            total, size=limit, replace=False)
        a = self.faces[ids//3, ids % 3]
        b = self.faces[ids//3, (ids+1) % 3]
        start, end = self.xyz[a], self.xyz[b]
        mask = np.all((np.maximum(start, end) >= other.low) & (np.minimum(start, end) <= other.high), axis=1)
        epsilon = max(1e-7, float(np.linalg.norm(self.high-self.low))*1e-6)
        hits, position = 0, None
        for i in np.flatnonzero(mask):
            origin = Vector(start[i])
            ray = Vector(end[i]) - origin
            length = ray.length
            if length <= 2*epsilon:
                continue
            ray.normalize()
            point, normal, face, distance = other.tree.ray_cast(origin+ray*epsilon, ray, length-2*epsilon)
            if (point is None or distance <= 0 or abs(normal.dot(ray)) < 1e-5
                    or (self is other and (a[i] in self.faces[face] or b[i] in self.faces[face]))):
                continue
            hits += 1
            if position is None:
                position = list(point)
        return hits, position


def contacts(graph, pairs, limit, warnings):
    surfaces = {}
    for a, b in pairs:
        for obj in (a, b):
            if obj not in surfaces:
                try:
                    surfaces[obj] = Surface(obj, graph)
                except ValueError as error:
                    warnings.add(f"Skipped {obj.name} on one or more frames ({error}).")
                    surfaces[obj] = None
        left, right = surfaces[a], surfaces[b]
        if not left or not right or np.any(np.minimum(left.high, right.high) < np.maximum(left.low, right.low)):
            continue
        hits, point = left.crossings(right, limit)
        if a != b:
            reverse, back = right.crossings(left, limit)
            hits += reverse
            point = point or back
        if hits:
            yield a.name, b.name, hits, point


def support_distance(point, contacts):
    # Distance to the convex support polygon in the ground plane (or a line
    # for two foot centers). A point inside a support triangle is stable.
    from mathutils.geometry import intersect_point_tri_2d
    if any(intersect_point_tri_2d(point, a, b, c) for a, b, c in itertools.combinations(contacts, 3)
           if abs((b-a).cross(c-a)) > 1e-10):
        return 0.
    distance = min((point-c).length for c in contacts)
    for a, b in itertools.combinations(contacts, 2):
        ab = b-a
        if ab.length_squared > 1e-12:
            t = max(0, min(1, (point-a).dot(ab)/ab.length_squared))
            distance = min(distance, (point-a-t*ab).length)
    return distance


def stance(rig, frames, samples, feet, hips, fps, p, issue):
    def setting(key, default):
        val = p.get(key, default)
        require(type(val) in (int, float) and math.isfinite(val) and abs(val) <= 1e7 and
                (key == "groundZ" or val > 0), f"Invalid {key}.")
        return val

    lows = [min(point.z for f in feet for point in sample[f]) for sample in samples]
    floor = setting("groundZ", float(np.percentile(lows, 5)))
    # Scale tolerances to the character, including non-unit armature scales.
    height = max((v.z for sample in samples for segment in sample.values() for v in segment),
                 default=floor) - floor
    if hips:
        height = max(height, 2*float(np.median([s[hips][0].z-floor for s in samples])))
    height = max(1e-4, height, 6*max((samples[0][f][1]-samples[0][f][0]).length for f in feet))
    band = setting("contactHeight", height*.035)
    speed = setting("slideSpeed", height*.08)
    margin = setting("balanceMargin", height*.1)
    previous = {}
    for i, sample in enumerate(samples):
        grounded, support = {}, []
        for f in feet:
            for index, pt in enumerate(sample[f]):
                if abs(pt.z-floor) <= band:
                    grounded[f, index] = pt
                    support.append(pt.xy)
            if i:
                seconds = (frames[i]-frames[i-1])/fps
                # A stationary toe during a heel pivot should not count as a slide.
                speeds = [((pt.xy-previous[key].xy).length/seconds, pt)
                          for key, pt in grounded.items() if key[0] == f and key in previous
                          and abs(pt.z-previous[key].z) <= band*.5]
                if speeds:
                    value, point = min(speeds, key=lambda pair: pair[0])
                    if value > speed:
                        issue("footSlide", i, rig.name, f, None, value, "units/s",
                              value/speed, point, i-1)
        if support and hips:
            point = sample[hips][0]
            value = support_distance(point.xy, support)
            if value > margin:
                issue("balance", i, rig.name, hips, None, value, "units", value/margin, point)
        previous = grounded
    return dict(groundZ=floor, contactHeight=band, slideSpeed=speed, balanceMargin=margin)


def render(folder, trajectories, frames, issues):
    # Orthographic front and plan projections share a scale. Rings mark the
    # starting position, solid dots the end, and coral crosses the worst frames.
    pixels = np.full((480, 960, 3), (23, 27, 37), np.uint8)
    pixels[::40, :] = pixels[:, ::40] = (35, 42, 55)
    pixels[:, 479:481] = (76, 86, 105)
    cloud = np.array([t["points"] for t in trajectories])
    bounds = cloud.reshape((-1, 3))
    if issues:
        bounds = np.vstack((bounds, [finding["point"] for finding in issues[:32]]))
    low, high = bounds.min(axis=0), bounds.max(axis=0)
    mid = (low+high)*.5
    scale = 408/max(float((high-low).max()), 1e-5)

    def dot(xy, radius, color, hollow=False):
        x, y = map(round, xy)
        if not (radius <= x < 960-radius and radius <= y < 480-radius):
            return
        dy, dx = np.ogrid[-radius:radius+1, -radius:radius+1]
        r2 = dx*dx+dy*dy
        mask = (r2 <= radius**2) & (r2 >= (radius-2)**2 if hollow else True)
        pixels[y-radius:y+radius+1, x-radius:x+radius+1][mask] = color

    def line(a, b, color, width=1):
        x, y = np.rint(np.linspace(a, b, int(np.abs(a-b).max())+2)).astype(int).T
        for d in range(-width, width+1):
            pixels[y+d, x] = pixels[y, x+d] = color

    for offset, vertical in ((0, 2), (480, 1)):
        def project(points):
            return (points-mid)[..., [0, vertical]] * (scale, -scale) + (offset+240, 240)

        # Blender axis colors, X to the right, Z or Y up.
        origin = np.array([offset+16, 464])
        line(origin, origin+[22, 0], (243, 96, 119))
        line(origin, origin-[0, 22], (91, 159, 255) if vertical == 2 else (132, 208, 88))
        for trail, positions in zip(trajectories, cloud):
            coords = project(positions)
            rgb = np.array(tuple(bytes.fromhex(trail["color"][1:])))
            for i in range(1, len(coords)):
                if not np.array_equal(coords[i-1], coords[i]):
                    fade = .35+.65*(frames[i]-frames[0])/(frames[-1]-frames[0])
                    line(coords[i-1], coords[i], rgb*fade)
            for xy in coords[::max(1, len(coords)//12)]:
                dot(xy, 2, rgb)
            dot(coords[0], 8, rgb, True)
            dot(coords[-1], 5, rgb)
        for finding in issues[:32]:
            xy = project(np.asarray(finding["point"]))
            if np.max(np.abs(xy-(offset+240, 240))) < 230:
                for delta in (np.array([5, 5]), np.array([5, -5])):
                    line(xy-delta, xy+delta, (255, 100, 91))
    # Load the same bundled PNG encoder as the bridge in either process.
    spec = importlib.util.spec_from_file_location("view", Path(__file__).with_name("view.py"))
    view = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(view)
    view.publish(folder, pixels)
    return dict(center=mid.tolist(), scale=scale)


def analyze(folder, cmd):
    scene = bpy.context.scene
    p = dict(cmd.get("params") or {})
    for key in ("frames", "other"):
        if key in cmd and key not in p:
            p[key] = cmd[key]
    if "bones" not in p and (p.get("bone") or cmd.get("bone")):
        p["bones"] = [p.get("bone") or cmd["bone"]]
    if "frame" in cmd and "frames" not in p:
        p["frames"] = [cmd["frame"]]
    frames = frames_for(scene, p)
    warnings = []
    obj, rig, pairs = targets(cmd, p, warnings)
    selected, feet, hips = joints(rig, p)
    joint_point = p.get("point", "head")
    require(joint_point in ("head", "tail"), "Choose head or tail for the tracked point.")
    tracked = list(dict.fromkeys(selected+feet+([hips] if hips else [])))
    fps = scene.render.fps/scene.render.fps_base
    paths = [dict(object=rig.name if b else obj.name, bone=b, point=joint_point if b else "origin",
                  color=COLORS[i], points=[])
             for i, b in enumerate(selected or [None])]
    spans, last, samples, skipped = [], {}, [], set()
    limit = min(8192, 1500000//max(1, len(frames)*sum(1+(a != b) for a, b in pairs)))

    def issue(kind, i, name, bone, other, value, unit, ratio, point, first=None):
        key = kind, name, bone, other
        prior, row = last.get(key, (-2, None))
        if prior != i-1:
            row = dict(kind=kind, object=name, bone=bone, other=other, unit=unit,
                       start=frames[i if first is None else first], value=-1)
            spans.append(row)
        last[key] = i, row
        row["end"] = frames[i]
        if value > row["value"]:
            severity = "high" if ratio >= 3 else "medium" if ratio >= 1.5 else "low"
            row.update(value=value, peak=frames[i], severity=severity, point=list(point))

    frame, subframe = scene.frame_current, scene.frame_subframe
    try:
        for i, f in enumerate(frames):
            scene.frame_set(f)
            graph = bpy.context.evaluated_depsgraph_get()
            evaluated = (rig if selected else obj).evaluated_get(graph)
            world = evaluated.matrix_world
            sample = {}
            for name in tracked:
                bone = evaluated.pose.bones[name]
                sample[name] = world @ bone.head, world @ bone.tail
            samples.append(sample)
            for path in paths:
                point = sample[path["bone"]][int(joint_point == "tail")] if path["bone"] else world.translation
                require(all(math.isfinite(v) for v in point), "Invalid evaluated joint coordinates.")
                path["points"].append([round(v, 6) for v in point])
            for name, other, hits, point in contacts(graph, pairs, limit, skipped):
                issue("clipping", i, name, None, other, hits, "edge crossings", hits, point)
    finally:
        scene.frame_set(frame, subframe=subframe)

    thresholds = {}
    if feet:
        thresholds = stance(rig, frames, samples, feet, hips, fps, p, issue)
    if rig and (not feet or not hips):
        warnings.append("Set feet and hips to enable both foot sliding and balance estimates.")
    if feet and len(frames) == 1:
        warnings.append("Foot sliding requires at least two samples.")
    if any(b-a > 1 for a, b in zip(frames, frames[1:])):
        warnings.append("Ranges summarize sampled frames. Narrow the range to check intervening frames.")
    if pairs:
        warnings.append("Edge crossings can miss enclosed or unsampled surfaces and include intentional contact.")
    if feet:
        warnings.append("Ground contact and balance use foot joints and projected hips. Check jumps and leans visually.")
    warnings.extend(sorted(skipped))
    spans.sort(key=lambda row: (("high", "medium", "low").index(row["severity"]), row["start"]))
    projection = render(folder, paths, frames, spans)
    return dict(name=obj.name, rig=rig.name if rig else None, fps=fps, frames=frames,
                feet=feet, hips=hips, thresholds=thresholds, trajectories=paths, space="world XYZ, Z up",
                pairs=[[a.name, b.name] for a, b in pairs], edgeLimit=limit, issues=spans[:128], projection=projection,
                issueCount=len(spans), warnings=warnings, image=True, width=960, height=480,
                legend="Front XZ | Top XY. Points follow frames. Ring to dot, red crosses mark peaks.")
