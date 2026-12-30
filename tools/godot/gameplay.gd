extends SceneTree
## Entry point for a disposable run of the game under its own project settings.

var options: Dictionary
var output: String
var nodes: Array = []
var cameras: Array = []
var count := 0

func _initialize() -> void:
    var args := OS.get_cmdline_user_args()
    output = args[0]
    options = JSON.parse_string(FileAccess.get_file_as_string(output.path_join("request.json")))
    run.call_deferred()

func finish(report: Dictionary) -> void:
    var file := FileAccess.open(output.path_join("report.json"), FileAccess.WRITE)
    file.store_string(JSON.stringify(report))
    file.close()
    quit()

func inspect(node: Node) -> void:
    count += 1
    var path := str(node.get_path())
    if node is Camera3D and node.is_current() or node is Camera2D and node.is_current():
        cameras.append(path)
    if nodes.size() < int(options.get("limit", 100)) and path.containsn(str(options.get("filter", ""))):
        var row := {"path":path, "type":node.get_class()}
        if node is Node3D:
            var pos: Vector3 = node.global_position
            row.position = [pos.x, pos.y, pos.z]
            row.rotation = str(node.global_rotation_degrees)
        elif node is Node2D or node is Control:
            var pos: Vector2 = node.global_position
            row.position = [pos.x, pos.y]
        if node is AnimationPlayer:
            row.animation = node.current_animation
            row.time = node.current_animation_position if node.is_playing() else 0
            row.clips = node.get_animation_list()
        if node is CharacterBody3D or node is CharacterBody2D:
            row.velocity = str(node.velocity)
            row.grounded = node.is_on_floor()
        if node is Node3D or node is CanvasItem:
            row.visible = node.is_visible_in_tree()
        nodes.append(row)
    for child in node.get_children():
        inspect(child)

func run() -> void:
    var scene := str(options.get("scene", ProjectSettings.get_setting("application/run/main_scene", "")))
    if scene.is_empty() or change_scene_to_file(scene) != OK:
        finish({"error":"Choose an imported res:// scene or configure a project main scene."})
        return
    await scene_changed
    var frames := maxi(1, int(options.get("frames", 5)))
    var inputs: Array = options.get("inputs", [])
    for tick in frames:
        for item in inputs:
            if int(item.get("frame",0)) != tick:
                continue
            var action := StringName(str(item.action))
            if not InputMap.has_action(action):
                finish({"error":"Unknown project input " + str(action)})
                return
            var event := InputEventAction.new()
            event.action = action
            event.pressed = item.get("pressed", true)
            event.strength = float(item.get("strength", 1.0))
            Input.parse_input_event(event)
        await physics_frame
    if options.action == "preview":
        await RenderingServer.frame_post_draw
        var pixels := root.get_texture().get_image()
        if pixels == null or pixels.is_empty() or pixels.save_png(output.path_join("frame.png")) != OK:
            finish({"error":"Game did not provide a rendered frame."})
            return
    if current_scene == null:
        finish({"error":"No active scene after playback."})
        return
    inspect(current_scene)
    finish({"scene":current_scene.scene_file_path, "frames":frames, "camera":cameras,
            "nodes":nodes, "nodeCount":count, "inputs":InputMap.get_actions()})
