"""Offscreen evaluated-mesh views and isolated background Cycles previews."""
import math
import os
import struct
import zlib
from contextlib import ExitStack, contextmanager

import bpy
import numpy as np
from mathutils import Matrix, Vector
from mathutils.bvhtree import BVHTree


def png(size, pixels, height=None, channels=3):
    # The original two-argument form also serves evaluation.py.
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", size, height or size, 8, 6 if channels == 4 else 2, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) +
            chunk(b"IDAT", zlib.compress(pixels, level=3)) + chunk(b"IEND", b""))


def publish(folder, pixels, name="view.png"):
    """Publish a complete preview without overwriting a different observation."""
    height, width, channels = pixels.shape
    rows = np.zeros((height, width * channels + 1), dtype=np.uint8)
    rows[:, 1:] = pixels.reshape(height, -1)
    path = folder / "view.part"
    try:
        path.write_bytes(png(width, rows.tobytes(), height, channels))
        path.replace(folder / name)
    finally:
        path.unlink(missing_ok=True)


def sheet(images, columns):
    """Compose tiles in reading order. Bound strips even for a long ring."""
    if len(images) == 1:
        return images[0]
    rows = math.ceil(len(images) / columns)
    height, width, channels = map(max, zip(*(image.shape for image in images)))
    scale = min(1., 2048 / max(height * rows, width * columns))
    h, w = max(1, int(height * scale)), max(1, int(width * scale))
    canvas = np.zeros((rows * h, columns * w, channels), dtype=np.uint8)
    canvas[:, :, :3] = (29, 32, 38)
    if channels == 4:
        canvas[:, :, 3] = 255
    for i, tile in enumerate(images):
        row, col = divmod(i, columns)
        # Keep the original pixels of smaller named views inside their cells.
        # Only long stream strips need downsampling.
        th, tw = tile.shape[:2]
        if scale < 1:
            th, tw = max(1, int(th * scale)), max(1, int(tw * scale))
            y = np.arange(th) * tile.shape[0] // th
            x = np.arange(tw) * tile.shape[1] // tw
            tile = tile[y[:, None], x]
        top, left = row*h + (h-th)//2, col*w + (w-tw)//2
        canvas[top:top+th, left:left+tw, :tile.shape[2]] = tile
    return canvas


def tint(mat):
    if not mat:
        return (200, 207, 220)
    rgb = mat.diffuse_color
    if mat.node_tree:
        for node in mat.node_tree.nodes:
            if node.type == "BSDF_PRINCIPLED" and not node.inputs["Base Color"].is_linked:
                rgb = node.inputs["Base Color"].default_value
                break
    return tuple(255 * max(0, min(1, n)) ** (1 / 2.2) for n in rgb[:3])


def geometry(obj, shaded=True):
    """Build one world-space BVH shared by every angle in this observation."""
    points, faces, colors = [], [], []
    vertices = triangles = 0
    graph = bpy.context.evaluated_depsgraph_get()
    objects = obj if isinstance(obj, list) else [obj] if obj else bpy.context.view_layer.objects
    for original in objects:
        if original.type != "MESH" or not original.visible_get():
            continue
        evaluated = original.evaluated_get(graph)
        mesh = evaluated.data
        count = len(mesh.loop_triangles)
        if not count:
            continue
        if vertices + len(mesh.vertices) > 400000 or triangles + count > 600000:
            raise ValueError("Inspection view too large. Request a single mesh.")
        xyz = np.empty((len(mesh.vertices), 3), dtype=np.float32)
        indices = np.empty((count, 3), dtype=np.int32)
        mesh.vertices.foreach_get("co", xyz.ravel())
        mesh.loop_triangles.foreach_get("vertices", indices.ravel())
        world = np.asarray(evaluated.matrix_world, dtype=np.float32)
        points.append(xyz @ world[:3, :3].T + world[:3, 3])
        faces.append(indices + vertices)
        vertices += len(xyz)
        triangles += count
        if shaded:
            palette = np.asarray([tint(s.material) for s in evaluated.material_slots] or [tint(None)],
                                 dtype=np.float32)
            slots = np.empty(count, dtype=np.int32)
            mesh.loop_triangles.foreach_get("material_index", slots)
            colors.append(palette[slots.clip(0, len(palette)-1)])
    if not faces:
        raise ValueError("No visible mesh triangles for inspection.")
    points = np.concatenate(points)
    if not np.isfinite(points).all():
        raise ValueError("Invalid evaluated mesh coordinates.")
    tree = BVHTree.FromPolygons(points.tolist(), np.concatenate(faces).tolist(), all_triangles=True)
    return tree, points, np.concatenate(colors) if colors else []


def bounds(points):
    return tuple((min(p[i] for p in points), max(p[i] for p in points)) for i in range(3))


def segments(obj, bone):
    world = obj.matrix_world
    if bone:
        yield world @ bone.head, world @ bone.tail
    elif obj.type == "MESH" and obj.data.edges:
        # Fixed stratified samples, rather than all potentially quadratic
        # triangle pairs. Include both ends of each edge for nearest distance.
        sample_count = min(128, len(obj.data.edges))
        for i in range(sample_count):
            edge = obj.data.edges[i * len(obj.data.edges) // sample_count]
            a, b = edge.vertices
            yield world @ obj.data.vertices[a].co, world @ obj.data.vertices[b].co
    else:
        yield world.translation, world.translation


def clearance(obj, bone, other, graph):
    target = other.evaluated_get(graph)
    tree, _, _ = geometry(other, shaded=False)
    edges = list(segments(obj, bone))
    points = [p for pair in edges for p in pair]
    source = bounds([obj.matrix_world @ Vector(corner) for corner in obj.bound_box]
                    if obj.type == "MESH" and not bone else points)
    dest = bounds([target.matrix_world @ Vector(corner) for corner in target.bound_box])
    overlap = all(a <= d and b >= c for (a, b), (c, d) in zip(source, dest))
    nearest = None
    for p in points:
        q, _, _, distance = tree.find_nearest(p)
        if q is not None and (nearest is None or distance < nearest["distance"]):
            nearest = dict(distance=distance, source=tuple(p), target=tuple(q))
    crossings = 0
    if overlap:
        for a, b in edges:
            direction = b - a
            if direction.length > 1e-8:
                hit, _, _, _ = tree.ray_cast(a, direction.normalized(), direction.length)
                crossings += int(hit is not None)
    return dict(boundsOverlap=overlap, sampledSegments=len(edges), surfaceHits=crossings, nearest=nearest)


def diagnose(cmd, obj):
    """Measure evaluated motion while preserving the user's scene and playhead."""
    scene = bpy.context.scene
    frame, subframe = scene.frame_current, scene.frame_subframe
    frames = cmd.get("frames") or [frame]
    if (not isinstance(frames, list) or not 1 <= len(frames) <= 24 or
            any(type(f) != int or f < scene.frame_start or f > scene.frame_end for f in frames)
            or frames != sorted(set(frames))):
        raise ValueError("Choose 1–24 increasing, distinct frames within this scene.")
    if not bpy.app.background and frames != [frame]:
        raise ValueError("Use a background Blender session to sample multiple frames.")
    bone_name = cmd.get("bone")
    if bone_name and not (obj.pose and bone_name in obj.pose.bones):
        raise ValueError("Choose a pose bone on this object.")
    other = None
    if cmd.get("other"):
        other = bpy.context.view_layer.objects.get(cmd["other"])
        if not other or other == obj or other.type != "MESH" or not other.visible_get():
            raise ValueError("Compare against a different visible mesh.")
    fps = scene.render.fps / scene.render.fps_base
    result = dict(name=obj.name, bone=bone_name, other=cmd.get("other"), fps=fps, samples=[],
                  distance=0, peakSpeed=0, peakDegreesPerSecond=0,
                  units="World scene units, seconds and degrees. Bone position follows the tip.")
    if other:
        result["limitations"] = ("Sampled edge hits and nearest endpoints are diagnostics only. "
                                 "Unsampled crossings or enclosed surfaces can be missed.")
    previous = None
    remaining = 2400000
    try:
        for f in frames:
            if scene.frame_current != f or (len(frames) > 1 and scene.frame_subframe):
                scene.frame_set(f)
            graph = bpy.context.evaluated_depsgraph_get()
            current = obj.evaluated_get(graph)
            world = current.matrix_world
            bone = current.pose.bones[bone_name] if bone_name else None
            position = world @ bone.tail if bone else world.translation.copy()
            rotation = (world @ bone.matrix if bone else world).to_quaternion()
            sample = dict(frame=f, position=tuple(position))
            if bone:
                sample["head"] = tuple(world @ bone.head)
            elif current.type == "MESH":
                sample["triangles"] = len(current.data.loop_triangles)
            if previous:
                prev_frame, point, q = previous
                seconds = (f - prev_frame) / fps
                distance = (position - point).length
                degrees = math.degrees(rotation.rotation_difference(q).angle)
                sample["speed"] = distance / seconds
                sample["degreesPerSecond"] = min(degrees, 360 - degrees) / seconds
                result["distance"] += distance
                result["peakSpeed"] = max(result["peakSpeed"], sample["speed"])
                result["peakDegreesPerSecond"] = max(result["peakDegreesPerSecond"],
                                                    sample["degreesPerSecond"])
            previous = f, position, rotation
            if other:
                remaining -= len(other.evaluated_get(graph).data.loop_triangles)
                if remaining < 0:
                    raise ValueError("Sample fewer frames for a high-density comparison.")
                sample.update(clearance(current, bone, other, graph))
            result["samples"].append(sample)
    finally:
        if (scene.frame_current, scene.frame_subframe) != (frame, subframe):
            scene.frame_set(frame, subframe=subframe)
    return result


DIRECTIONS = {"front": (0, -1, 0), "back": (0, 1, 0), "side": (1, 0, 0),
              "right": (1, 0, 0), "left": (-1, 0, 0), "top": (0, 0, 1),
              "bottom": (0, 0, -1), "iso": (1, -2, 1)}


def meshes(selection):
    """Virtual selection only. A character rig frames its visible skinned meshes."""
    objects = bpy.context.view_layer.objects
    if not selection:
        return [o for o in objects if o.type == "MESH" and o.visible_get()]
    roots = set()
    for name, uid in selection.items():
        obj = objects.get(name)
        if not obj or obj.session_uid != uid:
            raise ValueError("Inspection target changed. Refresh the selection.")
        roots.add(obj)
    groups = {o for o in roots if o.type in ("ARMATURE", "EMPTY")}
    return [o for o in objects if o.type == "MESH" and o.visible_get() and
            (o in roots or (groups and (o.find_armature() in groups or
                                       any(p in groups for p in o.parent_recursive))))]


def projection(points, angle, options):
    """Use one orthographic lens for both ray casting and native rendering."""
    frozen = options.get("lens")
    orbit = frozen["orbit"] if frozen else options.get("orbit", (0, 0))
    x, y, z = DIRECTIONS[angle]
    yaw = (math.atan2(x, -y) if x or y else 0.) + math.radians(orbit[0])
    pitch = math.atan2(z, math.hypot(x, y)) + math.radians(orbit[1])
    right = Vector((math.cos(yaw), math.sin(yaw), 0))
    eye = Vector((math.sin(yaw) * math.cos(pitch), -math.cos(yaw) * math.cos(pitch), math.sin(pitch)))
    up = eye.cross(right)
    low, high = points.min(axis=0), points.max(axis=0)
    if frozen:
        center, scale = Vector(frozen["center"]), frozen["scale"]
    else:
        center = Vector((low + high) * .5)
        plane = np.asarray((right, up), dtype=np.float32)
        span = np.abs((points - np.asarray(center, dtype=np.float32)) @ plane.T).max()
        scale = 2.15 * float(span) / options.get("zoom", 1.)
        dx, dy = options.get("pan", (0, 0))
        center += (dx * right + dy * up) * scale
    if not (math.isfinite(scale) and scale > 1e-8 and all(map(math.isfinite, center))):
        raise ValueError("Mesh has no finite projected area.")
    # Leave room along the view ray even if an edit moved the object past
    # the old camera. Orthographic framing does not depend on this distance.
    depth = max(.1, (Vector(high) - Vector(low)).length + (Vector((low + high) * .5) - center).length)
    lens = dict(angle=angle, orbit=list(orbit), center=list(center), scale=scale)
    return lens, center + eye * depth, right, up, eye, depth


def corners(objects):
    graph = bpy.context.evaluated_depsgraph_get()
    return np.asarray([current.matrix_world @ Vector(corner) for o in objects
                       for current in [o.evaluated_get(graph)] for corner in current.bound_box])


def comparison_pose(points, angle="iso"):
    """Fit once, including the evaluated world-space bounds of both states."""
    return projection(np.concatenate(points) if len(points) > 1 else points[0], angle, {})


def solid(surface, pose, size):
    tree, _, colors = surface
    lens, origin, right, up, eye, _ = pose
    step = lens["scale"] / size
    light = (eye + up * .7 - right * .4).normalized()
    origin = origin + (up - right) * ((size - 1) * step / 2)
    down, across, ray = -up * step, right * step, -eye
    pixels = np.empty((size, size, 3), dtype=np.uint8)
    pixels[:] = (29, 32, 38)
    # Keep Python work per ray small. Shade a row at a time in NumPy.
    cast = tree.ray_cast
    for row in range(size):
        start = origin + down * row
        hits, faces, shades = [], [], []
        for col in range(size):
            _, normal, index, _ = cast(start, ray)
            if index is not None:
                hits.append(col)
                faces.append(index)
                shades.append(.38 + .62 * abs(normal.dot(light)))
            start += across
        if hits:
            pixels[row, hits] = np.minimum(255, 12 + colors[faces] * np.asarray(shades)[:, None])
    return pixels


def render_pixels(preview, folder):
    """Save through Blender's display transform, including the project's look."""
    path = folder / "view.render.png"
    preview.render.filepath = str(path)
    try:
        status = bpy.ops.render.render(write_still=False, scene=preview.name)
        result = bpy.data.images.get("Render Result")
        if "FINISHED" not in status or result is None:
            raise ValueError("No Cycles preview rendered.")
        result.save_render(filepath=str(path), scene=preview)
        # Render Result.pixels is not populated in background Blender. Load
        # only our own PNG as data to avoid a second color transformation.
        image = bpy.data.images.load(str(path), check_existing=False)
        try:
            image.colorspace_settings.is_data = True
            width, height = image.size
            pixels = np.empty((height, width, 4), dtype=np.float32)
            image.pixels.foreach_get(pixels.ravel())
            return np.rint(pixels[::-1] * 255).clip(0, 255).astype(np.uint8)
        finally:
            bpy.data.images.remove(image)
    finally:
        path.unlink(missing_ok=True)


def lights(names=None):
    """Resolve a private light selection without toggling scene visibility."""
    objects = bpy.context.view_layer.objects
    if names is None:
        return [obj for obj in objects if obj.type in ("LIGHT", "LIGHT_PROBE")
                and not obj.hide_render and obj.visible_get()]
    if isinstance(names, str):
        names = [names]
    if not isinstance(names, list) or not all(isinstance(n, str) for n in names):
        raise ValueError("Choose lights by object name.")
    result = []
    for name in dict.fromkeys(names):
        obj = objects.get(name)
        if not obj or obj.type not in ("LIGHT", "LIGHT_PROBE"):
            raise ValueError(f"Inspection light {name!r} is missing or changed.")
        result.append(obj)
    return result


def cycles(folder, objects, pose, options):
    """Never render in a user's window, mutate shared IDs or use a project output path."""
    scene = bpy.context.scene
    if not bpy.app.background:
        raise ValueError("Use a background Blender session for Cycles previews.")
    if not pose and (not scene.camera or scene.camera.type != "CAMERA"):
        raise ValueError("Camera inspection needs an active scene camera.")
    size = options["resolution"]
    neutral = options["shading"] == "textured"
    with ExitStack() as cleanup:
        preview = scene.copy()
        cleanup.callback(bpy.data.scenes.remove, preview)
        render = preview.render
        render.engine = "CYCLES"
        render.use_compositing = False
        render.use_sequencer = False
        render.use_multiview = False
        render.use_border = False
        render.use_motion_blur = False
        render.use_freestyle = False
        render.use_stamp = False
        render.use_persistent_data = False
        render.use_simplify = False
        render.threads_mode = "FIXED"
        # Leave headroom for the director and other workers during lit previews.
        render.threads = min(8, max(1, (os.cpu_count() or 4) // 2))
        render.image_settings.file_format = "PNG"
        render.image_settings.color_depth = "8"
        render.image_settings.color_mode = "RGBA"
        width = render.resolution_x * render.pixel_aspect_x
        height = render.resolution_y * render.pixel_aspect_y
        render.resolution_percentage = 100
        render.pixel_aspect_x = render.pixel_aspect_y = 1
        render.resolution_x = size if pose else max(4, round(width * size / max(width, height)))
        render.resolution_y = size if pose else max(4, round(height * size / max(width, height)))

        if pose:
            # Only the copy's root collection is private. Never unlink from
            # a nested collection or toggle hide_render on a shared object.
            available = lights()
            sources = available if options.get("lights") is None else lights(options["lights"])
            if options.get("selection") or neutral or sources != available:
                root = preview.collection
                for child in list(root.children):
                    root.children.unlink(child)
                for obj in list(root.objects):
                    root.objects.unlink(obj)
                for obj in objects + ([] if neutral else sources):
                    root.objects.link(obj)
            if neutral or (not sources and not scene.world):
                world = bpy.data.worlds.new("Studio preview")
                cleanup.callback(bpy.data.worlds.remove, world)
                world.color = (.85, .85, .85)
                if world.node_tree:
                    background = next((node for node in world.node_tree.nodes if node.type == "BACKGROUND"), None)
                    if background:
                        background.inputs["Color"].default_value = (.85, .85, .85, 1)
                        background.inputs["Strength"].default_value = 1
                preview.world = world
            lens, origin, right, up, eye, depth = pose
            data = bpy.data.cameras.new("Studio preview")
            cleanup.callback(bpy.data.cameras.remove, data)
            camera = bpy.data.objects.new("Studio preview", data)
            cleanup.callback(bpy.data.objects.remove, camera, do_unlink=True)
            data.type = "ORTHO"
            data.ortho_scale = lens["scale"]
            data.clip_start, data.clip_end = .001, depth * 3
            camera.matrix_world = Matrix((right, up, eye)).transposed().to_4x4()
            camera.location = origin
            preview.collection.objects.link(camera)
            preview.timeline_markers.clear()
            preview.camera = camera

        denoise = options.get("denoise", True)
        engine = preview.cycles
        engine.device = "CPU"
        engine.shading_system = False
        engine.samples = options.get("samples", 12)
        engine.max_bounces = 5
        engine.use_denoising = denoise
        if denoise:
            engine.denoiser = "OPENIMAGEDENOISE"
        engine.time_limit = options.get("timeLimit", 15)
        for layer in preview.view_layers:
            layer.use = layer.name == bpy.context.view_layer.name
            layer.samples = 0
            layer.cycles.use_denoising = denoise
        pixels = render_pixels(preview, folder)
        lighting = "Neutral environment" if neutral else "Scene lighting"
        info = dict(samples=engine.samples, denoise=denoise,
                    projection=f"{lighting}. Cycles materials and textures" +
                               (" with OpenImageDenoise." if denoise else "."))
        if not pose:
            info["camera"] = scene.camera.name
        elif not neutral:
            info["lights"] = [obj.name for obj in sources]
        return pixels, info


@contextmanager
def at_frame(frame, rendering=False):
    """Evaluate a private frame for either a render or a detached comparison."""
    scene, layer = bpy.context.scene, bpy.context.view_layer
    original = scene.frame_current, scene.frame_subframe
    if frame is not None and not scene.frame_start <= frame <= scene.frame_end:
        raise ValueError("Frame outside this scene. Reconfigure the viewport.")
    if not bpy.app.background:
        if frame not in (None, original[0]):
            raise ValueError("Sample other frames in a background Blender session.")
        yield
        return
    change = frame is not None and (frame, 0) != original
    if not change and not rendering:
        yield
        return
    # Frame changes can trigger a bound timeline camera. Preserve it along
    # with selection, even if a frame handler or the renderer raises.
    camera, active = scene.camera, layer.objects.active
    selected = {obj for obj in layer.objects if obj.select_get(view_layer=layer)}
    try:
        if change:
            scene.frame_set(frame)
        yield
    finally:
        try:
            if (scene.frame_current, scene.frame_subframe) != original:
                scene.frame_set(original[0], subframe=original[1])
        finally:
            if scene.camera != camera:
                scene.camera = camera
            for obj in layer.objects:
                if obj.select_get(view_layer=layer) != (obj in selected):
                    obj.select_set(obj in selected, view_layer=layer)
            if layer.objects.active != active:
                layer.objects.active = active


def draw(folder, options, angles):
    """Desktop views are read-only. Rendering may also mutate selection."""
    with at_frame(options.get("frame"), options["shading"] != "solid" or angles == ["camera"]):
        return _draw(folder, options, angles)


def _draw(folder, options, angles):
    """Sample at the current evaluation time without touching the disk mailbox."""
    shading = options["shading"]
    size = options["resolution"]
    selection = options.get("selection") or {}
    info = dict(name=next(iter(selection)) if len(selection) == 1 else None,
                selection=list(selection), shading=shading, frame=bpy.context.scene.frame_current)
    if angles == ["camera"]:
        if selection:
            raise ValueError("Camera inspection renders the whole scene. Omit the object name.")
        pixels, details = cycles(folder, [], None, options)
        return pixels, dict(info, angle="camera", **details)

    objects = meshes(selection)
    if not objects:
        raise ValueError("No visible mesh for this selection.")
    if shading == "solid":
        surface = geometry(objects)
        points = surface[1]
        info.update(triangles=len(surface[2]), projection="Orthographic evaluated meshes with approximate base colors.")
    else:
        points = corners(objects)
    tiles, lenses = [], []
    for angle in angles:
        pose = projection(points, angle, options)
        lenses.append(pose[0])
        if shading == "solid":
            pixels = solid(surface, pose, size)
        else:
            pixels, details = cycles(folder, objects, pose, options)
            info.update(details)
        tiles.append(pixels)
    if len(angles) == 1:
        info.update(angle=angles[0], lens=lenses[0], unitsPerPixel=lenses[0]["scale"] / size)
        return tiles[0], info
    columns = math.ceil(math.sqrt(len(tiles)))
    info.update(angle="angles", angles=angles, lenses=lenses, columns=columns, tileResolution=size)
    return sheet(tiles, columns), info


def capture(folder, obj, angle):
    """Legacy bridge entry point. New callers use stream.observe."""
    camera = angle == "camera"
    if not camera and angle not in DIRECTIONS:
        raise ValueError("Unknown inspection angle.")
    options = dict(resolution=1024 if camera else 384, shading="lit" if camera else "solid",
                   selection={obj.name: obj.session_uid} if obj else {})
    pixels, info = draw(folder, options, [angle])
    publish(folder, pixels)
    return dict(info, width=pixels.shape[1], height=pixels.shape[0])


def camera_view(folder):
    return capture(folder, None, "camera")
