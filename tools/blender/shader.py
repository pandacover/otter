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


def inspect(obj, params):
    if obj.type != "MESH" or not obj.data.is_editable:
        raise ValueError("Choose a local mesh.")
    index = params.get("slot", obj.active_material_index)
    if type(index) is not int or not 0 <= index < max(1,len(obj.material_slots)):
        raise ValueError("Choose an existing material slot.")
    mat = obj.material_slots[index].material if obj.material_slots else None
    nodes = mat.node_tree.nodes if mat and mat.node_tree else []
    graph = recipe(mat)
    default = dict(source="checker", a=hex_color(mat.diffuse_color) if mat else "#d5deec",
                   b="#395ca9", scale=5, roughness=mat.roughness if mat else .4,
                   metallic=mat.metallic if mat else 0, split=.5, bump=.3,
                   linkColor=True, linkRoughness=False, linkNormal=False)
    # Changes to an existing graph invalidate a pending replacement.
    signature = hashlib.sha256(repr((obj.session_uid, index, mat.session_uid if mat else None,
                                      graph, default)).encode())
    for node in nodes:
        signature.update(repr((node.name, node.type, node.mute)).encode())
        for socket in node.inputs:
            value = getattr(socket, "default_value", None)
            if hasattr(value, "__len__") and not isinstance(value, str):
                value = tuple(value)
            signature.update(repr(value).encode())
    if nodes:
        for link in mat.node_tree.links:
            signature.update(repr((link.from_node.name, link.to_node.name,
                                   link.from_socket.identifier, link.to_socket.identifier)).encode())
    return dict(token=signature.hexdigest(), slot=index, material=mat.name if mat else None,
                managed=bool(graph), graph=graph or default, nodes=len(nodes))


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


def apply(obj, params):
    if params.get("action") != "shader" or params.get("token") != inspect(obj, params)["token"]:
        raise ValueError("Shader changed. Inspect the material again.")
    graph = validate(params)
    if not obj.material_slots and sum(o.data == obj.data for o in bpy.data.objects) > 1:
        raise ValueError("Make this mesh single-user before adding a material slot.")
    index = params.get("slot", obj.active_material_index)
    old = obj.material_slots[index].material if obj.material_slots else None
    mat = bpy.data.materials.new("Studio • " + obj.name)
    try:
        build(mat, graph)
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
            obj.data.materials.append(mat)
    except Exception:
        bpy.data.materials.remove(mat)
        raise
    if old and old.users == 0 and KEY in old:
        bpy.data.materials.remove(old)
