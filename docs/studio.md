# Directing Blender in Studio

Describe what you want in a writable Zero conversation. The agent can open a
project by path, create a scene, or pick up the last save. Studio opens alongside
the conversation when the agent starts a scene. You can also use **Open model**
for a trusted Blender, GLB or VRM file. One conversation owns the active scene.

## Watch and give direction

- **Live** follows the agent's focus and frame. The label and highlights show
  where the agent is working. Pause follow to examine a moment. Use **Rejoin
  live** to catch up. Space plays a clip and the arrow keys step through it.
- **Comment** lets you click a surface and send a note. A pin follows its
  triangle while the mesh remains compatible. **Locate** returns to the spot.
- **Draw** freezes the visible frame for a pin, arrow or freehand mark. Write
  the instruction and use **Send feedback**. The original image and frame travel
  together even if the scene changed as you drew. Studio attaches a surface
  location only when the geometry still matches.
- Feedback goes to the running turn, or starts a turn when idle. Your chat
  draft stays in place. The agent can act at its next opportunity. A Blender
  operation already executing can finish first.
- **Project direction** stores preferences for future work in the same project.
  **History** holds visual choices, notes, imported references and editable saves.
  Mark a design approved or rejected and record why. A reference image by itself
  has no editable scene.

Closing the canvas leaves Blender running. **End scene session** in the scene
menu releases the worker so another conversation can use it. Ask the agent to
save a project copy to keep a standalone `.blend` at a chosen path.

## History and recovery

Studio saves the starting scene and combines nearby edits into recovery saves.
An automatic save can lag the latest edit. The most recent completed save is
the recovery point after a worker crash. A slow export alone never causes a
restart. If the app exits, the next writable request can resume from history.

Use a named save for a milestone you want to keep. Recent automatic saves
rotate while named versions and necessary branch ancestors remain. Restore
saves the outgoing scene first. A compatible restore stays inside the running
worker and refreshes the scene identity. Branching starts a separate worker
from the selected save, preserving the previous work in history.

## Agent workflow

Use `zero_blender` in the conversation that owns the work. A writable
`inspect` starts or resumes the worker. For an existing asset, open it first.

```json
{"op":"session","params":{"action":"open","path":"characters/lead.blend"}}
```

The other session actions are `status`, `new`, `resume` and `save`. Save takes
an unused `.blend` path. Inspect returns object names, project direction,
recent designs and surface comments. Read the director's instructions before
changing the scene. Use the exact object and bone names reported by Blender.

- `view` and `stream` give the agent visual feedback. Sample a frame or angle
  without moving the shared playhead. Use `details`, `diagnose` and `motion`
  to check rigging, animation and geometry.
- `edit` applies a transform, material setting, modifier or keyframe.
  For mesh, rig, animation, shading and other creation tools, use `study` and
  pass the returned token to `create`. Combine related edits with `batch`.
  Inspect the returned before and after images. If preview generation failed,
  inspect the applied scene before repeating anything.
- For arbitrary Blender work, the full-access owner can use `python` with
  `params.code`. Published code runs in the live background worker. Assign
  JSON-compatible output to `result`. Call `studio_update()` at useful
  intermediate steps. With `publish` set to false the code runs on a separate
  copy. Only run trusted code with full access.

```python
body = bpy.data.objects["Body"]
body.location.z += 0.02
studio_update("Raised the body", name=body.name, angle="front")
result = list(body.location)
```

Use `checkpoint` to save, list, show or restore editable versions. Use
`memory` to list, show or save designs. Search for the director's description
and inspect the image before restoring. Use the returned version ID to select
an exact match. Record an approved or rejected decision only when the director
gave it. Include the reason and set `userDecision` to true. Otherwise leave
the design as a candidate.

```jsonl
{"op":"checkpoint","params":{"action":"save","name":"Soft rim light","note":"Keep the face in shade"}}
{"op":"checkpoint","params":{"action":"list","query":"soft rim"}}
{"op":"memory","params":{"action":"list","query":"approved"}}
```

## Runtime and verification

The desktop app runs Blender in the background with file auto-execution
disabled. On Windows it searches the Blender Foundation installation directory.
Set `ZERO_BLENDER_EXE` before launching Zero to use a specific executable.
The 3D canvas decodes binary GLB previews on demand. The import limit for GLB
and VRM is 128 MiB. The preview limit is 256 MiB.

Simple transforms, eligible mesh deformations and material edits update the
loaded model directly. Other edits need a fresh export. The last good scene
stays visible while the replacement loads. A long native Blender operation can
only publish progress when control returns to Python. Animation export samples
up to 3,600 frames. If a playable clip cannot be exported the canvas can show
the evaluated frame instead.

Run the component and worker checks headlessly with Blender installed.

```sh
bun run test src/studio
cargo test --locked -p zero studio:: -- --ignored --test-threads=1
```
