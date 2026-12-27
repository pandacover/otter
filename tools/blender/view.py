"""Small CPU-only inspection views, independent of Blender's renderer and camera."""
import math
import struct
import zlib

import bpy
from mathutils import Vector
from mathutils.bvhtree import BVHTree


def png(size, pixels):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) +
            chunk(b"IDAT", zlib.compress(pixels, level=3)) + chunk(b"IEND", b""))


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
    vertices, faces, colors = [], [], []
    graph = bpy.context.evaluated_depsgraph_get()
    for original in ([obj] if obj else bpy.context.view_layer.objects):
        if original.type != "MESH" or not original.visible_get():
            continue
        evaluated = original.evaluated_get(graph)
        mesh = evaluated.data
        base = len(vertices)
        if base + len(mesh.vertices) > 400000 or len(faces) + len(mesh.loop_triangles) > 600000:
            raise ValueError("Inspection view too large. Request a single mesh.")
        world = evaluated.matrix_world
        if shaded:
            palette = [tint(s.material) for s in evaluated.material_slots] or [tint(None)]
        vertices.extend(world @ v.co for v in mesh.vertices)
        for tri in mesh.loop_triangles:
            a, b, c = tri.vertices
            faces.append((base + a, base + b, base + c))
            if shaded:
                colors.append(palette[min(tri.material_index, len(palette) - 1)])
    if not faces:
        raise ValueError("No visible mesh triangles for inspection.")
    return BVHTree.FromPolygons(vertices, faces, all_triangles=True), vertices, colors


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


def camera_view(folder):
    scene = bpy.context.scene
    if not bpy.app.background or not scene.camera or scene.camera.type != "CAMERA":
        raise ValueError("Camera inspection needs a background scene with an active camera.")
    # A temporary linked copy keeps render properties, color depth and layer
    # overrides out of the working scene. Never use its configured output path.
    preview = scene.copy()
    try:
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
        render.use_simplify = True
        render.simplify_subdivision_render = 1
        render.simplify_child_particles_render = 0.1
        render.threads_mode = "FIXED"
        render.threads = 2
        render.image_settings.file_format = "PNG"
        render.image_settings.color_depth = "8"
        render.image_settings.color_mode = "RGBA"
        path = folder / "view.part.png"
        render.filepath = str(path)
        width = render.resolution_x * render.pixel_aspect_x
        height = render.resolution_y * render.pixel_aspect_y
        render.resolution_percentage = 100
        render.pixel_aspect_x = render.pixel_aspect_y = 1
        render.resolution_x = max(4, round(width * 512 / max(width, height)))
        render.resolution_y = max(4, round(height * 512 / max(width, height)))
        preview.cycles.device = "CPU"
        preview.cycles.shading_system = False
        preview.cycles.samples = 4
        preview.cycles.max_bounces = 3
        preview.cycles.use_denoising = False
        preview.cycles.time_limit = 8
        for layer in preview.view_layers:
            layer.samples = 0
        status = bpy.ops.render.render(write_still=False, scene=preview.name)
        image = bpy.data.images.get("Render Result")
        if "FINISHED" not in status or image is None:
            raise ValueError("No camera preview rendered.")
        image.save_render(filepath=str(path), scene=preview)
        path.replace(folder / "view.png")
        return dict(angle="camera", camera=scene.camera.name, frame=scene.frame_current,
                    width=render.resolution_x, height=render.resolution_y, samples=4,
                    projection="Scene camera. Low-sample Cycles preview with simplified geometry, "
                               "no compositing, motion blur or sequencer.")
    finally:
        bpy.data.scenes.remove(preview)


def capture(folder, obj, angle):
    if angle == "camera":
        if obj:
            raise ValueError("Camera inspection renders the whole scene. Omit the object name.")
        return camera_view(folder)
    directions = {"front": (0, -1, 0), "side": (1, 0, 0), "top": (0, 0, 1), "iso": (1, -2, 1)}
    if angle not in directions:
        raise ValueError("Unknown inspection angle.")
    tree, vertices, colors = geometry(obj)
    eye = Vector(directions[angle]).normalized()
    right = Vector((1, 0, 0)) if angle == "top" else Vector((0, 0, 1)).cross(eye).normalized()
    up = eye.cross(right)
    light = (eye + up * 0.7 - right * 0.4).normalized()
    low = Vector(min(v[i] for v in vertices) for i in range(3))
    high = Vector(max(v[i] for v in vertices) for i in range(3))
    center = (low + high) / 2
    span = max(max(abs((v - center).dot(axis)) for axis in (right, up)) for v in vertices)
    if span < 1e-8:
        raise ValueError("Mesh has no projected area.")
    size = 384
    step = 2.15 * span / size
    origin = center + eye * (high - low).length + (up - right) * ((size - 1) * step / 2)
    down, across, ray = -up * step, right * step, -eye
    pixels = bytearray()
    for row in range(size):
        pixels.append(0)  # PNG scanline filter None
        start = origin + down * row
        for col in range(size):
            _, normal, index, _ = tree.ray_cast(start + across * col, ray)
            if index is None:
                pixels.extend((29, 32, 38))
            else:
                shade = 0.38 + 0.62 * abs(normal.dot(light))
                pixels.extend(min(255, int(12 + n * shade)) for n in colors[index])
    temp = folder / "view.part"
    temp.write_bytes(png(size, pixels))
    temp.replace(folder / "view.png")
    return dict(angle=angle, frame=bpy.context.scene.frame_current, triangles=len(colors),
                name=obj.name if obj else None, unitsPerPixel=step,
                projection="Orthographic evaluated mesh surfaces. Approximate base colors, no textures or scene lights.")
