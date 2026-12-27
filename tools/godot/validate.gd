extends SceneTree
## Load the same runtime scene that the game will instance, in a blank project.

func _initialize() -> void:
    call_deferred("_validate")

func _fail(reason: String) -> void:
    _finish({"error": reason})

func _finish(result: Dictionary) -> void:
    var f := FileAccess.open("res://result.json", FileAccess.WRITE)
    if f:
        f.store_string(JSON.stringify(result))
        f.close()
    quit()

func _validate() -> void:
    var scene := load("res://Studio.tscn") as PackedScene
    if not scene:
        _fail("Could not load the Studio runtime scene.")
        return
    var instance = scene.instantiate()
    root.add_child(instance)
    instance.set_process(false)
    if instance.issue:
        _fail(instance.issue)
        return
    var model: Node3D = instance.model
    var meshes := model.find_children("*", "MeshInstance3D", true, false)
    if model is MeshInstance3D:
        meshes.push_back(model)
    if meshes.is_empty():
        _fail("The imported model contains no mesh.")
        return
    var rigs := model.find_children("*", "Skeleton3D", true, false)
    var nodes := model.find_children("*", "Node3D", true, false)
    nodes.push_back(model)
    var clips := []
    var player: AnimationPlayer = instance.player
    if player:
        if player.get_animation_list().size() > 64:
            _fail("Validate at most 64 clips at once.")
            return
        player.callback_mode_process = AnimationMixer.ANIMATION_CALLBACK_MODE_PROCESS_MANUAL
        for clip in player.get_animation_list():
            if clip == "RESET":
                continue
            var animation := player.get_animation(clip)
            var target := player.get_node(player.root_node)
            var missing := 0
            for i in animation.get_track_count():
                var path := animation.track_get_path(i)
                var node := target.get_node_or_null(NodePath(path.get_concatenated_names()))
                if not node:
                    missing += 1
                elif node is Skeleton3D and path.get_subname_count() == 1 and animation.track_get_type(i) in [
                    Animation.TYPE_POSITION_3D, Animation.TYPE_ROTATION_3D, Animation.TYPE_SCALE_3D
                ] and node.find_bone(path.get_subname(0)) == -1:
                    missing += 1
            player.play(clip)
            var samples := clampi(ceili(animation.length * 6.0) + 1, 2, 25)
            for i in samples:
                player.seek(animation.length * float(i) / (samples-1), true)
                for node in nodes:
                    if not node.global_transform.is_finite():
                        _fail("Invalid node pose in " + clip)
                        return
                for rig in rigs:
                    for bone in rig.get_bone_count():
                        if not rig.get_bone_global_pose(bone).is_finite():
                            _fail("Invalid bone pose in " + clip)
                            return
            clips.append({"name":clip,"seconds":animation.length,"tracks":animation.get_track_count(),
                "missing":missing,"samples":samples})
    _finish({"engine":Engine.get_version_info().string,"meshes":meshes.size(),"rigs":rigs.size(),"clips":clips})
