extends Node3D
## Instance Studio.tscn in a development scene. Poll only in a local debug game.
## The relay accepts model bytes and playback coordinates, never code or paths.

var model: Node3D
var player: AnimationPlayer
var issue := ""
var generation := ""
var command_id := ""
var elapsed := 0.0
var base: String
var relay: String

func _ready() -> void:
    base = get_script().resource_path.get_base_dir()
    relay = "res://.godot/" + base.get_file()
    set_process(OS.is_debug_build() and not Engine.is_editor_hint())
    _reload()
    if is_processing():
        _poll()

func _reload() -> void:
    var document := GLTFDocument.new()
    var state := GLTFState.new()
    var path := base + "/model.glb"
    var data := FileAccess.get_file_as_bytes(path)
    if data.is_empty() or document.append_from_buffer(data, "", state) != OK:
        issue = "Godot could not parse the GLB."
        return
    var next := document.generate_scene(state) as Node3D
    if not next:
        issue = "Godot could not instantiate the model."
        return
    if model:
        remove_child(model)
        model.queue_free()
    model = next
    add_child(model)
    var players := model.find_children("*", "AnimationPlayer", true, false)
    player = null if players.is_empty() else players[0] as AnimationPlayer
    issue = ""

func _process(delta: float) -> void:
    elapsed += delta
    if elapsed < 0.25:
        return
    elapsed = 0.0
    _poll()

func _poll() -> void:
    var control := relay + ".control"
    if not FileAccess.file_exists(control):
        return
    var stream := FileAccess.open(control, FileAccess.READ)
    if not stream or stream.get_length() > 4096:
        return
    var message = JSON.parse_string(stream.get_as_text())
    stream.close()
    if not message is Dictionary or not message.get("id") is String or not message.get("generation") is String:
        return
    if generation != message.generation:
        if not generation.is_empty():
            _reload()
        generation = message.generation
    if command_id != message.id:
        command_id = message.id
        if issue.is_empty() and player and message.get("clip") is String and player.has_animation(message.clip):
            var clip: String = message.clip
            player.play(clip)
            player.seek(clampf(float(message.get("time",0)),0,player.get_animation(clip).length),true)
            if not message.get("playing", false):
                player.pause()
    var output := FileAccess.open(relay + ".feedback", FileAccess.WRITE)
    if output:
        output.store_string(JSON.stringify({
            "id": command_id, "generation": generation, "issue": issue,
            "clip": player.assigned_animation if player else "",
            "time": player.current_animation_position if player and not player.assigned_animation.is_empty() else 0.0,
            "playing": player and player.is_playing(),
        }))
        output.close()
