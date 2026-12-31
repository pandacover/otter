"""Map Studio tile pixels and saved surface pins back to an editable brush."""
import math

import bpy
import numpy as np
from mathutils import Vector
from mathutils.geometry import barycentric_transform

view = None  # The bridge injects its bundled renderer.


def _coordinates(obj, params):
    name = params.get("shapeKey")
    if not name:
        return obj.data.vertices
    keys = obj.data.shape_keys
    key = keys.key_blocks.get(name) if keys else None
    if not key:
        raise ValueError("Choose an existing shape key on this mesh.")
    return key.data


def _target(obj, objects, points):
    # view.geometry concatenates evaluated meshes in selection order, skipping
    # empty meshes. Its BVH primitive IDs are offsets into loop_triangles.
    graph = bpy.context.evaluated_depsgraph_get()
    first = vertex = 0
    for original in objects:
        mesh = original.evaluated_get(graph).data
        if not mesh.loop_triangles:
            continue
        if original == obj:
            return mesh, first, points[vertex:vertex + len(mesh.vertices)]
        first += len(mesh.loop_triangles)
        vertex += len(mesh.vertices)
    raise ValueError(f"{obj.name} has no visible surface in this view.")


def _tile(obj, options, pixels):
    if not options or not options.get("lens") or pixels is None:
        raise ValueError("Pick a pixel in a rendered orthographic tile.")
    size = options["resolution"]
    if pixels.shape[:2] != (size, size):
        raise ValueError("Use the original square tile for this view.")
    objects = view.meshes(options.get("selection"))
    solid = options["shading"] == "solid"
    if not solid:
        bounds = view.corners(objects)
        objects = [o for o in objects if not o.hide_render and o.visible_camera]
    tree, points, _ = view.geometry(objects, shaded=False)
    pose = view.projection(points if solid else bounds, options["lens"]["angle"], options)
    return tree, pose, _target(obj, objects, points)


def _cast(tree, pose, options, pixel):
    size = options["resolution"]
    if (not isinstance(pixel, (list, tuple)) or len(pixel) != 2 or
            any(type(v) not in (float, int) or not 0 <= v < size for v in pixel)):
        raise ValueError(f"Choose a pixel [x, y] inside the {size} x {size} tile, from the top left.")
    x, y = pixel
    lens, origin, right, up, eye, depth = pose
    step = lens["scale"] / size
    mid = (size - 1) / 2
    if options["shading"] == "solid":
        # Match solid's row start and float32 increments, even at silhouettes.
        start = origin + (up - right) * (mid * step) + (-up * step) * y
        across = right * step
        for _ in range(int(x)):
            start += across
        start += across * (x - int(x))
        return tree.ray_cast(start, -eye)
    start = origin + right * ((x - mid) * step) + up * ((mid - y) * step)
    near = .001  # view.cycles uses an orthographic camera with these clip planes.
    point, normal, face, distance = tree.ray_cast(start - eye * near, -eye, depth * 3 - near)
    return point, normal, face, distance + near if distance is not None else None


def _pin(tree, pin):
    # Captured triangle indices belong to the GLB, which can split and reorder
    # vertices. Only the Blender-world anchor survives that conversion.
    if not pin.get("worldAtCapture"):
        raise ValueError("Place a new surface pin with a world position.")
    point = Vector(pin["worldAtCapture"])
    hit = tree.find_nearest(point)
    if hit[0] is not None and pin.get("normalAtCapture"):
        normal = Vector(pin["normalAtCapture"])
        if hit[1].dot(normal) < .999:
            # At shared edges or coincident shells prefer the captured side.
            nearby = tree.find_nearest_range(point, hit[3] + 1e-6)
            return max(nearby, key=lambda h: (h[1].dot(normal), -h[3]), default=hit)
    return hit


def _frame(params, options):
    frame = options.get("frame") if options else None
    return (params.get("pin") or {}).get("frame", frame)


def resolve(obj, params, options, pixels):
    """Return JSON-ready local brush parameters and hit metadata.

    Depth measures distance from the tile's camera plane for pixels, or from
    the captured world position to the evaluated surface for a saved pin.
    """
    pin = params.get("pin")
    if pin is not None and (not isinstance(pin, dict) or pin.get("name", obj.name) != obj.name):
        raise ValueError("Choose a saved surface pin on this object.")
    with view.at_frame(_frame(params, options)):
        if pin is not None:
            tree, points, _ = view.geometry([obj], shaded=False)
            mesh, first, world = _target(obj, [obj], points)
            point, normal, face, depth = _pin(tree, pin)
        else:
            tree, pose, (mesh, first, world) = _tile(obj, options, pixels)
            point, normal, face, depth = _cast(tree, pose, options, params.get("pixel"))
        if face is None:
            raise ValueError("The stroke missed the mesh surface.")
        if not first <= face < first + len(mesh.loop_triangles):
            raise ValueError(f"Another mesh covers this pixel. Choose a visible point on {obj.name}.")

        triangle = mesh.loop_triangles[face - first]
        ids = list(triangle.vertices)
        cage = obj.data
        if (len(mesh.vertices) != len(cage.vertices) or len(mesh.loops) != len(cage.loops)
                or any(cage.loops[j].vertex_index != i for j, i in zip(triangle.loops, ids))):
            raise ValueError("The evaluated triangle has no matching editable topology.")
        # The inverse object transform alone cannot undo skinning or a mixed
        # shape. Carry the hit through the same three vertices in edit space.
        coords = _coordinates(obj, params)
        posed = [Vector(world[i]) for i in ids]
        a, b, c = (coords[i].co for i in ids)
        center = barycentric_transform(point, *posed, a, b, c)
        local_normal = (b - a).cross(c - a).normalized()
        if not local_normal.length_squared:
            raise ValueError("The editable triangle is collapsed.")
        # On a long, thin triangle the nearest vertex can belong to a neighbor.
        offsets = np.empty((len(coords), 3), dtype=np.float32)
        coords.foreach_get("co", offsets.ravel())
        offsets -= np.asarray(center, dtype=np.float32)
        index = int(np.einsum("ij,ij->i", offsets, offsets).argmin())
        local = dict(center=list(center), normal=list(local_normal), index=index)
        hit = dict(local, name=obj.name, frame=bpy.context.scene.frame_current,
                   world=list(point), worldNormal=list(normal), depth=depth, triangle=face - first)
        if pin is not None:
            hit.update(pinId=pin.get("id"))
        else:
            hit.update(viewId=params.get("viewId"), pixel=params["pixel"])
        return dict(params, **local), hit


def _screen(pose, point, size):
    lens, origin, right, up, eye, _ = pose
    delta = point - origin
    mid, scale = (size - 1) / 2, size / lens["scale"]
    return mid + delta.dot(right) * scale, mid - delta.dot(up) * scale, -delta.dot(eye)


def _overlay(image, tree, pose, world, coords, plan, pixel):
    """Show displacement at the visible, posed vertices of the unedited tile."""
    size = len(image)
    eye = pose[4]
    epsilon = pose[5] * 1e-6
    radius = max(2, round(size / 180))
    dy, dx = np.ogrid[-radius:radius+1, -radius:radius+1]
    disc = dx*dx + dy*dy <= radius*radius
    heat = np.zeros((size + 2*radius, size + 2*radius), dtype=np.float32)
    for i, final in plan.items():
        point = Vector(world[i])
        x, y, depth = _screen(pose, point, size)
        x, y = round(x), round(y)
        if not (0 <= x < size and 0 <= y < size):
            continue
        if tree.ray_cast(point + eye * depth, -eye, depth - epsilon)[0] is not None:
            continue
        patch = heat[y:y+len(disc), x:x+len(disc)]
        np.maximum(patch, (final - coords[i].co).length, out=patch, where=disc)
    heat = heat[radius:-radius, radius:-radius]
    mask = heat > 0
    if mask.any():
        amount = heat[mask, None] / heat.max()
        tint = (1 - amount) * (52, 224, 255) + amount * (255, 122, 48)
        image[mask, :3] = image[mask, :3] * .2 + tint * .8
    # Keep the exact hit distinct from the nearest editable vertex.
    x, y = pixel
    r = radius + 4
    dy, dx = np.ogrid[:size, :size]
    d2 = (dx - x)**2 + (dy - y)**2
    image[(d2 <= (r+2)**2) & (d2 >= (r-2)**2), :3] = (22, 27, 36)
    image[((d2 <= (r+1)**2) & (d2 >= (r-1)**2)) | (d2 <= 2), :3] = (255, 249, 222)


def preview(folder, obj, params, options, pixels, plan):
    """Publish an affected-vertex overlay without painting the stream buffer."""
    pin = params.get("pin")
    frame = _frame(params, options)
    with view.at_frame(frame):
        if pin and (pixels is None or not options or options.get("frame") != frame):
            surface = view.geometry([obj])
            tree, world, _ = surface
            point, normal, _, _ = _pin(tree, pin)
            # Face the surface and frame the affected area, even on a small
            # feature of a full character. No scene camera is created.
            orbit = [math.degrees(math.atan2(normal.x, -normal.y)),
                     math.degrees(math.atan2(normal.z, normal.xy.length))]
            extent = max((Vector(world[i]) - point).length for i in plan)
            scale = max(2.6 * extent, float(np.ptp(world, axis=0).max()) * .05)
            lens = dict(angle="front", orbit=orbit, center=list(point), scale=scale)
            pose = view.projection(world, "front", dict(lens=lens))
            image = view.solid(surface, pose, 512)
            pixel = _screen(pose, point, len(image))[:2]
        else:
            tree, pose, (_, _, world) = _tile(obj, options, pixels)
            image = pixels.copy()
            pixel = (_screen(pose, Vector(pin["worldAtCapture"]), len(image))[:2]
                     if pin else params["pixel"])
        _overlay(image, tree, pose, world, _coordinates(obj, params), plan, pixel)
        view.publish(folder, image)
        return dict(image=True, width=image.shape[1], height=image.shape[0],
                    frame=bpy.context.scene.frame_current, lens=pose[0], affected=len(plan))
