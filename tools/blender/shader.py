"""A bounded graph of real Blender shader nodes. Build off-scene before swapping."""
import hashlib
import json
import math
import re

import bpy
from mathutils import Color

KEY = "zero_shader_v1"


def validate(p):
    graph = {}
    for key in ("a", "b"):
        code = p.get(key)
        if not isinstance(code, str) or not re.fullmatch("#[0-9a-fA-F]{6}", code):
            raise ValueError("Choose two ramp colors.")
        graph[key] = code
    for key, low, high in (("scale", .1, 80), ("roughness", 0, 1),
                           ("metallic", 0, 1), ("split", .02, .98), ("bump", 0, 1)):
        n = p.get(key)
        if type(n) not in (float, int) or not math.isfinite(n) or not low <= n <= high:
            raise ValueError(f"Choose {key} between {low} and {high}.")
        graph[key] = n
    if p.get("source") not in ("checker", "noise", "gradient"):
        raise ValueError("Choose a supported texture node.")
    graph["source"] = p["source"]
    for key in ("linkColor", "linkRoughness", "linkNormal"):
        if type(p.get(key)) is not bool:
            raise ValueError("Specify each shader connection.")
        graph[key] = p[key]
    return graph


def preview(obj):
    if obj.type != "MESH":
        return None
    recipes = []
    for slot in obj.material_slots:
        graph = recipe(slot.material)
        if graph:
            recipes.append(dict(material=slot.material.name, graph=graph))
    return recipes or None


def recipe(mat):
    if not mat or KEY not in mat:
        return None
    try:
        raw = mat[KEY]
        if isinstance(raw, str) and len(raw) < 1024:
            graph = validate(json.loads(raw))
            # Other Studio tools can change still-unlinked inputs.
            shader = mat.node_tree.nodes.get("Zero Surface")
            if shader:
                graph["metallic"] = shader.inputs["Metallic"].default_value
                graph["roughness"] = shader.inputs["Roughness"].default_value
                if not graph["linkColor"]:
                    graph["a"] = hex_color(shader.inputs["Base Color"].default_value)
                return graph
    except (AttributeError, TypeError, ValueError, KeyError):
        pass
    return None


def hex_color(rgb):
    return "#" + "".join(f"{max(0,min(255,round(x*255))):02x}" for x in
                         Color(rgb[:3]).from_scene_linear_to_srgb())


# Node creation is limited to built-in material nodes. Never execute scripts,
# change nested groups, or write arbitrary Blender ID or class properties.
NODE_TYPES = (
    "BsdfPrincipled BsdfDiffuse BsdfGlass BsdfGlossy BsdfTransparent BsdfHairPrincipled "
    "BsdfTranslucent SubsurfaceScattering VolumePrincipled Emission MixShader AddShader OutputMaterial "
    "Math VectorMath Value RGB Mix MixRGB ValToRGB RGBToBW HueSaturation BrightContrast Gamma Invert "
    "Clamp MapRange CombineXYZ SeparateXYZ CombineColor SeparateColor Blackbody Fresnel LayerWeight "
    "TexCoord UVMap VertexColor Attribute NewGeometry ObjectInfo CameraData LightPath Mapping VectorRotate "
    "TexImage TexNoise TexChecker TexGradient TexVoronoi TexWave TexMagic TexBrick TexWhiteNoise "
    "Bump NormalMap Normal Displacement VectorDisplacement Bevel AmbientOcclusion"
).split()
PROPERTIES = (
    "label location mute operation blend_type data_type factor_mode vector_type space "
    "interpolation projection extension noise_dimensions noise_type gradient_type voronoi_dimensions "
    "feature distance distribution subsurface_method component mode clamp_type use_clamp clamp_factor "
    "clamp_result use_alpha invert normalize uv_map layer_name attribute_name attribute_type"
).split()
ACTIONS = (
    "Study slot (default active) with offset and limit (1–10). nodeTree shows identifiers, indices, values "
    "and editable properties. links are incoming to the page. Use the returned token and slot. "
    "action nodes, ops (1–64): {op:add,type:ShaderNodeMath,node:unique name,location:[x,y]}, "
    "{op:set,node,input OR output (socket id or index) OR property,value}, "
    "{op:link,from:[node,socket],to:[node,socket]} replaces an existing input unless replace=false, "
    "{op:unlink,node,input} or {op:unlink,from,to}, {op:delete,node}. create/disconnect/remove are aliases. "
    "Use scene-linear RGBA. Edit the existing material for all users by default, or singleUser=true for an object copy. "
    "Direct edits clear Studio's recipe preview. Alternatively action shader plus graph fields assigns a new material."
)


def plain(value):
    if isinstance(value, bpy.types.ID):
        return dict(name=value.name, uid=value.session_uid)
    if isinstance(value, float) and not math.isfinite(value):
        return None
    if value is None or isinstance(value, (bool, str, float, int)):
        return value
    return [plain(n) for n in value]


def properties(node):
    return {k: plain(getattr(node, k)) for k in PROPERTIES
            if k in node.bl_rna.properties and not node.is_property_readonly(k)
            and node.bl_rna.properties[k].type not in ("POINTER", "COLLECTION")}


def sockets(collection):
    for index, s in enumerate(collection):
        value = getattr(s, "default_value", None)
        yield dict(index=index, name=s.name, id=s.identifier, type=s.type, value=plain(value),
                   enabled=s.enabled and not s.is_unavailable, linked=s.is_linked,
                   writable=value is not None and not isinstance(value, bpy.types.ID)
                   and not s.is_property_readonly("default_value"))


def describe(node):
    row = dict(node=node.name, type=node.bl_idname, location=list(node.location),
               properties=properties(node), inputs=list(sockets(node.inputs)), outputs=list(sockets(node.outputs)))
    if hasattr(node, "color_ramp"):
        ramp = node.color_ramp
        row["ramp"] = [[p.position, *p.color] for p in ramp.elements]
        row["interpolation"] = ramp.interpolation
    for key in ("image", "node_tree"):
        if hasattr(node, key):
            row[key] = plain(getattr(node, key))
    return row


def inspect(obj, params):
    if obj.type != "MESH" or not obj.data.is_editable:
        raise ValueError("Choose a local mesh.")
    index = params.get("slot", obj.active_material_index)
    if type(index) is not int or not 0 <= index < max(1, len(obj.material_slots)):
        raise ValueError("Choose an existing material slot.")
    slot = obj.material_slots[index] if obj.material_slots else None
    mat = slot.material if slot else None
    tree = mat.node_tree if mat else None
    graph = recipe(mat)
    default = dict(source="checker", a=hex_color(mat.diffuse_color) if mat else "#d5deec",
                   b="#395ca9", scale=5, roughness=mat.roughness if mat else .4,
                   metallic=mat.metallic if mat else 0, split=.5, bump=.3,
                   linkColor=True, linkRoughness=False, linkNormal=False)
    signature = hashlib.sha256(repr((obj.session_uid, obj.data.session_uid, index, slot.link if slot else None,
                                      plain(mat), mat.users if mat else 0, graph, default)).encode())
    offset, limit = params.get("offset", 0), params.get("limit", 10)
    if type(offset) is not int or offset < 0 or type(limit) is not int or not 1 <= limit <= 10:
        raise ValueError("Choose a nonnegative node offset and limit 1–10.")
    nodes = tree.nodes if tree else []
    page, links = [], []
    # Hash the entire graph even for a partial page. Include outputs such as
    # Value and RGB, mode-dependent sockets and node settings as well as links.
    for i, node in enumerate(nodes):
        row = describe(node)
        signature.update(repr(row).encode())
        if offset <= i < offset + limit:
            page.append(row)
    if tree:
        names = {row["node"] for row in page}
        for link in tree.links:
            edge = {"from": [link.from_node.name, link.from_socket.identifier],
                    "to": [link.to_node.name, link.to_socket.identifier]}
            signature.update(repr((edge, link.is_muted)).encode())
            if link.to_node.name in names:
                links.append(edge)
    # Stay within zero_blender's 64 KiB study budget for socket-heavy materials.
    while len(page) > 1 and len(json.dumps([page, links])) > 52000:
        last = page.pop()["node"]
        links = [edge for edge in links if edge["to"][0] != last]
    return dict(token=signature.hexdigest(), slot=index, material=mat.name if mat else None,
                users=mat.users if mat else 0, editable=not mat or (mat.is_editable and not mat.library),
                managed=bool(graph), graph=graph or default, nodes=len(nodes), actions=ACTIONS,
                nodeTypes=["ShaderNode" + t for t in NODE_TYPES if hasattr(bpy.types, "ShaderNode" + t)],
                nodeTree=page, links=links, offset=offset,
                nextOffset=offset + len(page) if offset + len(page) < len(nodes) else None)


def linear(code):
    return (*Color(tuple(x/255 for x in bytes.fromhex(code[1:]))).from_srgb_to_scene_linear(), 1)


def build(mat, graph):
    mat.use_nodes = True
    tree = mat.node_tree
    tree.nodes.clear()
    wire = tree.links.new

    def node(kind, x, y):
        n = tree.nodes.new("ShaderNode" + kind)
        n.location = (x, y)
        return n

    shader = node("BsdfPrincipled", 320, 200)
    shader.name = "Zero Surface"
    wire(shader.outputs[0], node("OutputMaterial", 650, 200).inputs["Surface"])
    shader.inputs["Base Color"].default_value = mat.diffuse_color = linear(graph["a"])
    shader.inputs["Roughness"].default_value = mat.roughness = graph["roughness"]
    shader.inputs["Metallic"].default_value = mat.metallic = graph["metallic"]
    coords = node("TexCoord", -960, 180)
    mapping = node("Mapping", -740, 180)
    mapping.inputs["Scale"].default_value = (graph["scale"],) * 3
    wire(coords.outputs["Generated"], mapping.inputs["Vector"])
    source = graph["source"]
    texture = node({"checker":"TexChecker","noise":"TexNoise","gradient":"TexGradient"}[source], -490, 180)
    wire(mapping.outputs[0], texture.inputs["Vector"])
    if source != "gradient":
        texture.inputs["Scale"].default_value = 1
    ramp = node("ValToRGB", -220, 230)
    wire(texture.outputs["Fac"], ramp.inputs["Fac"])
    start, end = ramp.color_ramp.elements
    start.color, end.color = linear(graph["a"]), linear(graph["b"])
    start.position = max(0, graph["split"] - .25)
    end.position = min(1, graph["split"] + .25)
    if graph["linkColor"]:
        wire(ramp.outputs["Color"], shader.inputs["Base Color"])
    if graph["linkRoughness"]:
        wire(texture.outputs["Fac"], shader.inputs["Roughness"])
    if graph["linkNormal"]:
        bump = node("Bump", 0, -90)
        bump.inputs["Strength"].default_value = graph["bump"]
        bump.inputs["Distance"].default_value = .05
        wire(texture.outputs["Fac"], bump.inputs["Height"])
        wire(bump.outputs["Normal"], shader.inputs["Normal"])
    mat[KEY] = json.dumps(graph, separators=(",", ":"))


def node_at(tree, name):
    node = tree.nodes.get(name) if isinstance(name, str) else None
    if not node:
        raise ValueError(f"Unknown node {name!r}. Use its exact name.")
    return node


def socket_at(tree, pair, output=False):
    if not isinstance(pair, list) or len(pair) != 2:
        raise ValueError("Supply [node name, socket identifier or index].")
    node = node_at(tree, pair[0])
    group = node.outputs if output else node.inputs
    key = pair[1]
    if type(key) is int and 0 <= key < len(group):
        return group[key]
    if isinstance(key, str):
        for socket in group:
            if socket.identifier == key:
                return socket
        matching = [s for s in group if s.name == key]
        if len(matching) == 1:
            return matching[0]
    raise ValueError(f"Unknown or ambiguous socket {key!r} on {node.name}.")


def assign(target, key, value):
    prop = target.bl_rna.properties.get(key)
    if not prop or prop.is_readonly or prop.type not in ("BOOLEAN", "INT", "FLOAT", "STRING", "ENUM"):
        raise ValueError("Choose an editable value property.")
    size = getattr(prop, "array_length", 0)
    if size and (not isinstance(value, list) or len(value) != size):
        raise ValueError(f"Expected {size} components for {key}.")
    for item in value if size else [value]:
        if prop.type == "BOOLEAN":
            valid = type(item) is bool
        elif prop.type in ("STRING", "ENUM"):
            valid = isinstance(item, str) and len(item) <= 1024 and "\0" not in item
        else:
            valid = (type(item) in (int, float) and (prop.type != "INT" or type(item) is int)
                     and math.isfinite(item) and prop.hard_min <= item <= prop.hard_max)
        if not valid:
            raise ValueError(f"Invalid {key} value or range.")
    setattr(target, key, value)


def connect(tree, op):
    source = socket_at(tree, op.get("from"), True)
    target = socket_at(tree, op.get("to"))
    if any(not s.enabled or s.is_unavailable for s in (source, target)):
        raise ValueError("Enable both sockets in the node settings first.")
    if target.is_linked and not op.get("replace", True):
        raise ValueError("Disconnect this input before linking.")
    if source.type == "SHADER" and target.type != "SHADER":
        raise ValueError("Shader outputs require shader inputs.")
    # Blender can accept a link before a dependency cycle is detected.
    outgoing = {}
    for edge in tree.links:
        outgoing.setdefault(edge.from_node, []).append(edge.to_node)
    todo, seen = [target.node], set()
    while todo:
        node = todo.pop()
        if node == source.node:
            raise ValueError("A shader link cannot create a cycle.")
        if node not in seen:
            seen.add(node)
            todo.extend(outgoing.get(node, []))
    link = tree.links.new(source, target)
    if not link or not link.is_valid:
        raise ValueError("Incompatible shader sockets.")


def change_nodes(tree, ops):
    for op in ops:
        if not isinstance(op, dict):
            raise ValueError("Choose an operation for each node edit.")
        kind = op.get("op")
        if kind in ("create", "add"):
            node_type = op.get("type")
            if node_type not in ["ShaderNode" + t for t in NODE_TYPES] or not hasattr(bpy.types, node_type):
                raise ValueError("Choose one of the inspected nodeTypes.")
            node = tree.nodes.new(node_type)
            node.select = False
            if "node" in op:
                node.name = op["node"]
                if node.name != op["node"]:
                    raise ValueError("Choose a unique node name.")
            if "location" in op:
                assign(node, "location", op["location"])
        elif kind == "link":
            connect(tree, op)
        elif kind in ("disconnect", "unlink"):
            target = socket_at(tree, op.get("to", [op.get("node"), op.get("input")]))
            source = socket_at(tree, op["from"], True) if "from" in op else None
            links = [l for l in target.links if source is None or l.from_socket == source]
            if not links:
                raise ValueError("No matching connection on that input.")
            for link in links:
                tree.links.remove(link)
        elif kind in ("remove", "delete"):
            tree.nodes.remove(node_at(tree, op.get("node")))
        elif kind == "set":
            node = node_at(tree, op.get("node"))
            if sum(k in op for k in ("input", "output", "property")) != 1 or "value" not in op:
                raise ValueError("Set exactly one input, output or property and supply value.")
            if "property" in op:
                key = op["property"]
                if key not in properties(node):
                    raise ValueError("Choose one of the inspected editable node properties.")
                assign(node, key, op["value"])
            else:
                output = "output" in op
                socket = socket_at(tree, [node.name, op["output" if output else "input"]], output)
                if not output and socket.is_linked:
                    raise ValueError("Disconnect the input before setting its default.")
                assign(socket, "default_value", op["value"])
        else:
            raise ValueError("Use add, set, link, unlink or delete.")


def bind(obj, index, mat):
    if obj.material_slots:
        slot = obj.material_slots[index]
        original = slot.link
        try:
            slot.link = "OBJECT"
            slot.material = mat
        except Exception:
            slot.link = original
            raise
    else:
        if obj.data.users > 1 and any(o != obj and o.data == obj.data for o in bpy.data.objects):
            raise ValueError("Make this mesh single-user before adding a material slot.")
        obj.data.materials.append(mat)


def apply(obj, params):
    info = inspect(obj, params)
    if params.get("token") != info["token"]:
        raise ValueError("Shader changed. Inspect the material again.")
    if not obj.is_editable or obj.mode != "OBJECT":
        raise ValueError("Choose an editable mesh in Object Mode.")
    action, index = params.get("action"), info["slot"]
    old = obj.material_slots[index].material if obj.material_slots else None
    recipe_edit = action == "shader"
    single = params.get("singleUser", False)
    if type(single) is not bool:
        raise ValueError("singleUser must be true or false.")
    if recipe_edit:
        graph = validate(params)
    else:
        ops = params.get("ops") if action == "nodes" else [dict(params, op=action)]
        if not isinstance(ops, list) or not 1 <= len(ops) <= 64:
            raise ValueError("Supply 1–64 node operations.")
        if old and not single and not info["editable"]:
            raise ValueError("Use singleUser=true to edit a local copy of a linked material.")
    # Validate the complete sequence on an isolated graph before touching a
    # user's material. Replay on the same ID to preserve all shared references.
    staged = old.copy() if old and not recipe_edit else bpy.data.materials.new("Studio • " + obj.name)
    try:
        if recipe_edit:
            build(staged, graph)
        else:
            if not staged.node_tree:
                staged.use_nodes = True
            change_nodes(staged.node_tree, ops)
            if KEY in staged:
                del staged[KEY]
            if old and not single:
                if not old.node_tree:
                    old.use_nodes = True
                change_nodes(old.node_tree, ops)
                if KEY in old:
                    del old[KEY]
                return
        bind(obj, index, staged)
        staged = None
    finally:
        if staged:
            bpy.data.materials.remove(staged)
    if old and old.users == 0 and KEY in old:
        bpy.data.materials.remove(old)
