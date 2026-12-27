"""Bounded additions to a mesh stack. Never bake or replace source geometry."""
import bpy

presets = {
    # Type, adjustable property, default, inclusive range for magnitude, other settings.
    "bevel": ("BEVEL", "width", 0.01, (0.001, 1), dict(segments=2, limit_method="ANGLE")),
    "solidify": ("SOLIDIFY", "thickness", 0.01, (0.001, 1), {}),
    "subdivision": ("SUBSURF", "levels", 1, (1, 2), {}),
    "mirror": ("MIRROR", None, None, (), dict(use_axis=(True, False, False))),
    "smooth": ("SMOOTH", "factor", 0.5, (0, 1), {}),
    "array": ("ARRAY", "count", 2, (2, 8), dict(relative_offset_displace=(1.1, 0, 0))),
    "decimate": ("DECIMATE", "ratio", 0.5, (0.1, 1), {}),
    "wireframe": ("WIREFRAME", "thickness", 0.02, (0.001, 1), {}),
}
amounts = {kind: field for kind, field, *_ in presets.values() if field}


def signature(obj):
    return tuple((m.persistent_uid, m.name, m.type, m.show_viewport, m.show_render,
                  getattr(m, amounts[m.type]) if m.type in amounts else None)
                 for m in obj.modifiers)


def guard(obj, mod):
    # Capture plain values, including settings the user may later change in
    # Blender. The modifier must still be at the same position to be removed.
    settings = []
    for prop in mod.bl_rna.properties:
        if prop.is_readonly or prop.identifier in {"show_expanded", "is_active"}:
            continue
        value = getattr(mod, prop.identifier)
        if prop.type == "POINTER":
            value = value.as_pointer() if value else None
        elif getattr(prop, "is_array", False):
            value = tuple(value)
        settings.append((prop.identifier, value))
    return signature(obj), tuple(settings)


def add(obj, edit):
    if obj.type != "MESH" or not obj.is_editable or obj.mode != "OBJECT":
        raise ValueError("Choose an editable mesh in Object Mode.")
    if obj.animation_data and (obj.animation_data.action or obj.animation_data.nla_tracks):
        raise ValueError("Use Blender to review modifier dependencies on animated stacks.")
    if edit.get("value") not in presets:
        raise ValueError("Unsupported modifier.")
    kind, prop, default, limits, fixed = presets[edit["value"]]
    settings = fixed.copy()
    amount = edit.get("amount", default)
    if prop:
        if (type(amount) not in (int, float) or
                not limits[0] <= (abs(amount) if kind == "SOLIDIFY" else amount) <= limits[1]):
            raise ValueError("Modifier amount outside the supported range.")
        if kind in {"SUBSURF", "ARRAY"}:
            if amount != int(amount):
                raise ValueError("Subdivision levels and array counts must be integers.")
            amount = int(amount)
        if kind == "SUBSURF":
            settings["render_levels"] = amount
        settings[prop] = amount
    elif "amount" in edit:
        raise ValueError("Mirror does not accept an amount.")
    if len(obj.modifiers) >= 32 or any(m.type == kind and m.name.startswith("Studio ") for m in obj.modifiers):
        raise ValueError("Review the existing modifier stack before adding more.")
    evaluated = obj.evaluated_get(bpy.context.evaluated_depsgraph_get()).data
    multiplier = {"ARRAY": amount, "WIREFRAME": 8, "BEVEL": 6}.get(kind, 1)
    if kind == "SUBSURF":
        multiplier = 4 ** amount
    if (len(evaluated.loops) > 400000 or len(evaluated.vertices) > 150000 or
            len(evaluated.loops) * multiplier > 1600000):
        raise ValueError("Use Blender to add modifiers on this high-density mesh.")
    mod = obj.modifiers.new("Studio " + edit["value"].title(), kind)
    try:
        for name, value in settings.items():
            setattr(mod, name, value)
        return guard(obj, mod)
    except Exception:
        obj.modifiers.remove(mod)
        raise


def undo(obj, after):
    if (not obj.is_editable or not obj.modifiers or signature(obj) != after[0]
            or guard(obj, obj.modifiers[-1]) != after):
        raise ValueError("Modifier settings or stack changed. Undo would overwrite newer work.")
    mod = obj.modifiers[-1]
    # Removing an animated modifier also destroys references to its properties.
    if obj.animation_data:
        prefix = mod.path_from_id()
        if (obj.animation_data.action or obj.animation_data.nla_tracks or
                any(fc.data_path.startswith(prefix) for fc in obj.animation_data.drivers)):
            raise ValueError("Inspect animation dependencies in Blender before removing this modifier.")
    obj.modifiers.remove(mod)
