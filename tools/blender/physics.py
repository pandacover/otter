"""Object-local hair, cloth, collision, particle, soft and rigid body controls."""
import hashlib
import math

import bpy

# Keep paths, ID pointers, global scene settings and disk cache operators out of
# object-scoped edits. Filter against the running Blender's RNA at inspection.
T = bpy.types
FIELDS = {
    "cloth": (T.ClothSettings,
              "quality mass air_damping time_scale vertex_group_mass pin_stiffness tension_stiffness "
              "compression_stiffness shear_stiffness bending_stiffness tension_damping compression_damping "
              "shear_damping bending_damping use_sewing_springs sewing_force_max use_pressure uniform_pressure_force "
              "use_internal_springs use_dynamic_mesh bending_model shrink_min shrink_max vertex_group_shrink"),
    "clothCollision": (T.ClothCollisionSettings,
                       "use_collision collision_quality distance_min friction damping impulse_clamp "
                       "use_self_collision self_distance_min self_friction self_impulse_clamp"),
    "collision": (T.CollisionSettings,
                  "thickness_inner thickness_outer damping absorption cloth_friction use_culling use_normal "
                  "damping_factor friction_factor permeability stickiness use_particle_kill"),
    "soft_body": (T.SoftBodySettings,
                  "mass friction speed use_goal vertex_group_goal goal_min goal_max goal_default goal_spring "
                  "goal_friction use_edges pull push damping plastic bend shear use_stiff_quads use_self_collision "
                  "ball_size ball_stiff ball_damp step_min step_max"),
    "rigid": (T.RigidBodyObject,
              "type enabled kinematic mass collision_shape mesh_source friction restitution linear_damping "
              "angular_damping use_margin collision_margin use_deactivation use_start_deactivated use_deform"),
    "hair": (getattr(T, "ParticleSettings", None),
             "count hair_length hair_step display_percentage display_step render_step child_type child_percent "
             "rendered_child_count child_length child_radius clump_factor clump_shape roughness_1 roughness_2 "
             "roughness_endpoint length_random root_radius tip_radius radius_scale shape use_hair_bspline "
             "kink kink_amplitude kink_frequency"),
    "particles": (getattr(T, "ParticleSettings", None),
                  "count frame_start frame_end lifetime lifetime_random emit_from physics_type mass particle_size "
                  "size_random normal_factor object_factor factor_random brownian_factor damping drag_factor "
                  "display_percentage use_die_on_collision"),
    "dynamics": (getattr(T, "ParticleSystem", None),
                 "seed child_seed use_hair_dynamics vertex_group_density vertex_group_length vertex_group_clump"),
    "hairCloth": (T.ClothSettings,
                  "quality mass bending_stiffness bending_damping air_damping internal_friction density_target "
                  "density_strength voxel_cell_size pin_stiffness time_scale"),
    "cache": (T.PointCache, "frame_start frame_end frame_step"),
}
SECTIONS = {
    "cloth": dict(settings="cloth", collision="clothCollision", cache="cache"),
    "collision": dict(settings="collision"),
    "soft_body": dict(settings="soft_body", cache="cache"),
    "rigid": dict(settings="rigid"),
    "hair": dict(settings="hair", dynamics="dynamics", cloth="hairCloth", collision="clothCollision", cache="cache"),
    "particles": dict(settings="particles", dynamics="dynamics", cache="cache"),
}
ACTIONS = (
    "Use token, action configure or remove, kind and optional modifier name. configure creates a missing system. "
    "Supply only changed fields in the listed sections. Examples: cloth settings {mass:0.3,quality:8,"
    "vertex_group_mass:'Pins'}, collision {use_self_collision:true}, cache {frame_start:1,frame_end:90}. "
    "Hair is a particle system on a mesh: settings {count:200,hair_length:0.2}, dynamics {use_hair_dynamics:true}, "
    "cloth {bending_stiffness:0.4}. Use singleUser:true to isolate shared particle settings. "
    "Rigid bodyType ACTIVE/PASSIVE, settings {collision_shape:'BOX',mass:2}. Rigid bodies participate in the scene world. "
    "Inspect later frames with view/stream. No baking, cache deletion or timeline changes."
)


def fields(kind, section):
    cls, names = FIELDS[SECTIONS[kind][section]]
    schema = cls.bl_rna.properties
    return {key: schema[key] for key in names.split() if key in schema and not schema[key].is_readonly
            and not (kind == "particles" and key == "use_hair_dynamics")}


def systems(obj):
    for mod in obj.modifiers:
        if mod.type == "PARTICLE_SYSTEM":
            ps = mod.particle_system
            if ps and ps.settings:
                yield "hair" if ps.settings.type == "HAIR" else "particles", mod
        elif mod.type in ("CLOTH", "SOFT_BODY", "COLLISION"):
            yield mod.type.lower(), mod
    if obj.rigid_body:
        yield "rigid", None


def targets(obj, kind, mod):
    if kind == "rigid":
        world = bpy.context.scene.rigidbody_world
        return dict(settings=obj.rigid_body, cache=world.point_cache if world else None)
    if kind in ("particles", "hair"):
        ps = mod.particle_system
        cloth = ps.cloth if kind == "hair" and ps.use_hair_dynamics else None
        return dict(settings=ps.settings, dynamics=ps, cache=ps.point_cache,
                    cloth=cloth.settings if cloth else None, collision=cloth.collision_settings if cloth else None)
    return dict(settings=mod.settings, collision=getattr(mod, "collision_settings", None),
                cache=getattr(mod, "point_cache", None))


def cache_status(cache):
    return dict(baked=bool(cache and cache.is_baked), baking=bool(cache and cache.is_baking),
                external=bool(cache and cache.use_external))


def inspect(obj, params):
    if obj.type != "MESH" or obj.mode != "OBJECT":
        raise ValueError("Choose an Object Mode mesh. Hair uses a particle emitter mesh.")
    data = []
    controls = {k: {section: list(fields(k, section)) for section in sections}
                for k, sections in SECTIONS.items() if FIELDS[k][0] is not None}
    for kind, mod in systems(obj):
        parts = targets(obj, kind, mod)
        entry = dict(kind=kind, modifier=mod.name if mod else None,
                     uid=getattr(mod, "persistent_uid", None), **cache_status(parts.get("cache")))
        for section, keys in controls[kind].items():
            if parts[section] is not None:
                entry[section] = {key: getattr(parts[section], key) for key in keys}
        if kind in ("hair", "particles"):
            ps = parts["dynamics"]
            entry.update(settingsUsers=ps.settings.users, settingsUID=ps.settings.session_uid, edited=ps.is_edited)
        data.append(entry)
    world = bpy.context.scene.rigidbody_world
    rigid_cache = cache_status(world.point_cache if world else None)
    groups = [g.name for g in obj.vertex_groups]
    signature = (obj.session_uid, obj.data.session_uid, groups, data, rigid_cache)
    token = hashlib.sha256(repr(signature).encode()).hexdigest()
    return dict(token=token, systems=data, controls=controls, actions=ACTIONS, groups=groups[:256],
                groupCount=len(groups), rigidCache=rigid_cache)


def validate(obj, kind, params):
    changes = {}
    for section in ("settings", "dynamics", "cloth", "collision", "cache"):
        if section not in params:
            continue
        if section not in SECTIONS[kind] or not isinstance(params[section], dict):
            raise ValueError(f"Choose an available settings section for {kind}.")
        changes[section] = dict(params[section])
    if "bodyType" in params:
        if kind != "rigid":
            raise ValueError("bodyType only applies to a rigid body.")
        changes.setdefault("settings", {})["type"] = params["bodyType"]
    if kind == "hair" and (changes.get("cloth") or changes.get("collision")):
        if not changes.setdefault("dynamics", {}).setdefault("use_hair_dynamics", True):
            raise ValueError("Enable hair dynamics to change its cloth solver.")
    for section, updates in changes.items():
        schema = fields(kind, section)
        for key, value in updates.items():
            prop = schema.get(key)
            if not prop:
                raise ValueError(f"Unavailable setting {section}.{key}. Inspect controls first.")
            if prop.type == "BOOLEAN":
                valid = type(value) is bool
            elif prop.type == "ENUM":
                valid = isinstance(value, str) and value in prop.enum_items.keys()
            elif prop.type == "STRING":
                valid = isinstance(value, str) and (not value or value in obj.vertex_groups)
            else:
                high = min(prop.hard_max, {"count": 100000, "hair_step": 64, "quality": 80,
                                           "child_percent": 100, "rendered_child_count": 100}.get(key, prop.hard_max))
                valid = (type(value) in (int, float) and (prop.type != "INT" or type(value) is int)
                         and math.isfinite(value) and prop.hard_min <= value <= high)
            if not valid:
                raise ValueError(f"Invalid {section}.{key}. Check its type, range, enum or vertex group.")
    return changes


def rigid_operation(obj, add):
    # Operators are required for membership in Blender's rigid body world.
    # Override only this invocation. Never select objects or seek the scene.
    with bpy.context.temp_override(object=obj, active_object=obj, selected_objects=[obj],
                                   selected_editable_objects=[obj]):
        op = bpy.ops.rigidbody.object_add if add else bpy.ops.rigidbody.object_remove
        if "FINISHED" not in op() or bool(obj.rigid_body) != add:
            raise ValueError("Blender could not update this object's rigid body.")


def create(obj, kind, name):
    if kind == "rigid":
        rigid_operation(obj, True)
        return None
    particle = kind in ("hair", "particles")
    mod = obj.modifiers.new(name or kind.title(), "PARTICLE_SYSTEM" if particle else kind.upper())
    try:
        if kind == "hair":
            mod.particle_system.settings.type = "HAIR"
        return mod
    except Exception:
        obj.modifiers.remove(mod)
        raise


def remove(obj, kind, mod):
    if kind == "rigid":
        rigid_operation(obj, False)
    else:
        obj.modifiers.remove(mod)


def configure(obj, kind, mod, changes, single):
    previous = []
    copied = None
    try:
        if kind in ("hair", "particles") and changes.get("settings"):
            ps = mod.particle_system
            if ps.is_edited and {"count", "hair_step", "hair_length"} & changes["settings"].keys():
                raise ValueError("Resize or regenerate unedited hair only.")
            if ps.settings.users > 1 or ps.settings.library or not ps.settings.is_editable:
                if not single:
                    raise ValueError("Choose singleUser=true to isolate these particle settings.")
                previous.append((ps, "settings", ps.settings))
                copied = ps.settings.copy()
                ps.settings = copied
        for section in ("settings", "dynamics", "cloth", "collision", "cache"):
            if not changes.get(section):
                continue
            # Enabling hair dynamics creates its cloth solver lazily.
            target = targets(obj, kind, mod)[section]
            if target is None:
                raise ValueError(f"Blender did not expose {section} on this system.")
            updates = changes[section]
            if "frame_start" in updates or "frame_end" in updates:
                start = updates.get("frame_start", target.frame_start)
                end = updates.get("frame_end", target.frame_end)
                if start > end:
                    raise ValueError("Cache or emission end precedes its start.")
                # Blender clamps one endpoint against the other on assignment.
                first = "frame_end" if start > target.frame_end else "frame_start"
                updates = dict(sorted(updates.items(), key=lambda pair: pair[0] != first))
            for key, value in updates.items():
                old = getattr(target, key)
                if old != value:
                    previous.append((target, key, old))
                    setattr(target, key, value)
            for key, value in updates.items():
                actual = getattr(target, key)
                if actual != value and not (type(actual) is float and math.isclose(value, actual, rel_tol=1e-5, abs_tol=1e-7)):
                    raise ValueError(f"Blender could not apply {section}.{key}.")
    except Exception:
        for target, key, old in reversed(previous):
            setattr(target, key, old)
        if copied and not copied.users:
            bpy.data.particles.remove(copied)
        raise


def apply(obj, params):
    info = inspect(obj, params)
    if params.get("token") != info["token"]:
        raise ValueError("Simulation settings changed. Study the object again.")
    if not obj.is_editable or obj.library:
        raise ValueError("Choose a local editable simulation object.")
    kind, action = params.get("kind"), params.get("action")
    if kind not in info["controls"] or action not in ("configure", "remove"):
        raise ValueError("Choose an inspected simulation kind and configure or remove.")
    name = params.get("modifier")
    single = params.get("singleUser", False)
    if type(single) is not bool or (name is not None and (not isinstance(name, str) or not name or kind == "rigid")):
        raise ValueError("Use a valid modifier name and boolean singleUser.")
    matches = [m for k, m in systems(obj) if k == kind and (not name or m and m.name == name)]
    if len(matches) > 1:
        raise ValueError("Specify the exact modifier name to choose one simulation.")
    if not matches and name and obj.modifiers.get(name):
        raise ValueError("The modifier name is already in use by another system.")
    if kind == "rigid" and any(info["rigidCache"].values()):
        raise ValueError("The scene's rigid body cache is baked, external or busy.")
    if matches and any(cache_status(targets(obj, kind, matches[0]).get("cache")).values()):
        raise ValueError("The simulation cache is baked, external or busy.")
    changes = validate(obj, kind, params)
    active = obj.modifiers.active
    particle = getattr(obj.particle_systems, "active", None)
    active_name, particle_name = active and active.name, particle and particle.name
    try:
        if action == "remove":
            if not matches or changes:
                raise ValueError("Remove one existing simulation without changing its settings.")
            return remove(obj, kind, matches[0])
        world = bpy.context.scene.rigidbody_world
        mod = matches[0] if matches else create(obj, kind, name)
        try:
            configure(obj, kind, mod, changes, single)
        except Exception:
            if not matches:
                orphan = mod.particle_system.settings if kind in ("hair", "particles") else None
                remove(obj, kind, mod)
                if orphan and not orphan.users:
                    bpy.data.particles.remove(orphan)
                if kind == "rigid" and not world and bpy.context.scene.rigidbody_world:
                    bpy.ops.rigidbody.world_remove()
            raise
    finally:
        if particle_name and particle_name in obj.particle_systems:
            obj.particle_systems.active_index = obj.particle_systems.find(particle_name)
        if active_name and active_name in obj.modifiers:
            obj.modifiers.active = obj.modifiers[active_name]
