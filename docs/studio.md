# Blender Studio in Zero

Open **Studio** in the title bar or search for it with Ctrl+K. The viewport sits
beside the task's normal conversation. The sample is local. One task owns the Blender connection and can
invite up to eight other tasks in the same project. Select a project or start a
scratch task before connecting.

## Work with a scene

- **Open model** starts a two-thread background Blender process with a trusted
  .blend file, self-contained GLB or VRM. The glTF importer handles VRM geometry.
  VRM-specific expressions, spring bones and custom shaders may not transfer.
  Keep the editable VRoid original.
- **Edit sample in Blender** transfers Kiko as six named meshes to a new
  headless session. The idle animation is a preview feature.
- **Blender** also offers a new headless scene, a new desktop window or a link
  to an already open Blender window. For an existing window, run the one-time
  command from Zero in Blender's Python console. It loads the bundled script
  into that session. Disconnect to remove the link.
- Choose a mesh in the tree or click it in the viewport. A linked selection
  updates Blender in Object Mode. Changes to the active Blender object
  also update Studio. The eye controls affect only the preview.
- Studio follows transforms on simple, unparented static meshes. Single-user
  materials with one slot and basic unlinked inputs can update in place.
  Desktop Blender can also stream vertex movement on eligible static meshes
  with distinct positions, up to 4,096 vertices per mesh and 8,192 total.
  Use **Refresh** after changing topology, parenting, visibility, rigs, complex
  materials or actions, and after opening another project in Blender. Drag to orbit, Shift-drag to
  pan and scroll to zoom. **Frame selection** fits a single mesh.
- Use a swatch or the color picker and **Apply in Blender**. Check the shared
  material count first. Linked shader inputs and complex materials may be
  read only. **Compare** shows the last two synced previews in one viewport
  when their combined estimated asset size fits the 96 MiB comparison budget.
  Comparison is visual and does not create a restorable checkpoint.
- **Save copy** writes a new .blend from headless Blender. Choose an unused
  destination. Check external resource paths after moving a project. Save
  interactive projects in Blender. Closing Studio keeps the link active.
  Disconnecting or quitting Zero ends a headless session and discards
  unsaved edits. Keep Zero in the tray to retain the session.

## Save a version or open a branch

Open **Scene checkpoints** in the owner's toolbar. Name the current scene and
choose **Save checkpoint**. Studio saves a complete Blender copy on this
device under the task's app data directory. Relative paths are remapped.
External textures and libraries still need their source files. Use **Save copy**
or Blender's Save As for a project file you manage outside Zero.

**Branch** opens the selected checkpoint in a new headless session. You can
do this from a disconnected task, including after restarting Zero. For an
existing headless session Studio saves a recovery copy of the outgoing scene
before switching. Disconnect an interactive Blender window first. The new
session starts in review mode with no guests. Its base version is marked in
the list. Saving another version records the branch it came from. Branches
are full scene copies.

### Merge a branch

Save a named base, open it with **Branch**, make changes and save another
named checkpoint. Branch from the same base again and work on the other
version. Choose **Merge** on the incoming checkpoint to compare both sides
with their common ancestor. Choose which changes to keep, resolving every
conflict, then use **Merge selected**. Studio saves a recovery checkpoint and
rechecks the plan in Blender before applying it. Reopen the plan if it is stale.

This works in background Blender for matching named objects with stable data
names, static unparented transforms and simple single-user color, roughness
and metallic settings. Mesh topology, animation, hierarchy, object creation
and deletion stay as they are in the current branch. A checkpoint needs
merge metadata for this comparison. For older versions, save a fresh base and
branch from it. Keep the common ancestor until the merge is complete.

Enabling **Live edits** first saves an automatic recovery copy. In a headless
session the first subsequent direct agent edit schedules another copy after
about a minute. Changes during that interval share a save. Recovery requires
a working link and space on disk. Save explicitly before closing, especially
for manual changes. Studio rotates automatic copies beyond the four most recent,
preserving active and requested bases. Named checkpoints remain until deleted.
Manage them in the owning task before deleting that task.

## Play an animation

Open an animated Blender project. Press **Play** below the viewport to loop
the current scene at its Blender frame rate. Drag the timeline to pause and
scrub, use **First frame** to rewind, or choose a speed from 0.25× to 2×.
With the viewport focused, Space toggles playback and the left and right
arrow keys step one frame.

Playback runs locally. **Go** sends the displayed frame to Blender. **Refresh**
reloads the timeline at Blender's current frame. In Compare, the previous
preview stays frozen while the current one plays.

Studio samples the active scene, including the rig and animated props, during
sync. For static scenes, unsupported exports or ranges longer than 3,600
frames, use **Frame** and **Go**. Shorten the range in Blender for playback.
Headless sessions open pose-mode projects in Object Mode. For a linked
desktop window, switch to Object Mode in Blender before refreshing.

### Direct manipulation and curves

Select an eligible static mesh and choose **Move**, **Rotate** or **Scale**.
Drag a handle to preview a local transform. Release to send one edit, or press
Escape to cancel. A newer edit to the same object invalidates a stale drag.
Use the numeric inspector for parented, constrained or animated objects.

Open **Frame range and curves** on the timeline. Drag across the graph to
select an inclusive range and choose **Range** to put the scope in your draft.
Pick a transform channel, bone and axis to inspect its curve. Drag a key
horizontally to change its frame or vertically to change the selected value.
Confirm the adjustment or discard it. Retiming refuses an occupied destination.
Use the interpolation picker for Bézier, linear or constant interpolation.
The display shows up to 256 key times per channel. Agents can use `keys`
to edit up to 32 distinct frames on one channel as one undoable change.

## Creation tools

Connect Blender, choose a mesh or armature in Object Mode and open **Create**
in the viewport toolbar. Use **Focus viewport** if you need more room. These
tools work in background and interactive sessions. Each structural edit first
saves a recovery checkpoint, so disk space and a writable checkpoint directory
are required. Use a named checkpoint for longer-term recovery. To undo a
structural edit, open the earlier checkpoint as a branch or use Blender undo
in an interactive session. Session history still handles individual channel
edits.

### Mesh, sculpting and weight paint

Choose **Mesh** and select vertex, edge or face. Click on the surface to find
the nearest element on the original mesh or inspect an exact index. The
orange marker shows the original cage, which can differ from the posed or
modified surface. The inspector shows the local center and vertex indices.

- Move the selection by a local XYZ offset, split an edge at its midpoint or
  extrude a face along its normal. Recalculate normals or repair by welding
  nearby vertices, dissolving degenerate edges and deleting isolated vertices.
  Review boundaries and non-manifold edges separately. Repair does not fill holes.
- With **Vertex** selected, open **Sculpt brush**. Click points on the mesh
  or add vertex indices in order, then choose **Preview stroke**. Check the
  displaced path and affected vertex count before **Apply stroke**. Positive
  strength raises the surface along the original normals. Negative strength
  indents it. Both radius and strength use mesh-local units. A wide brush can
  reach the opposite side of thin geometry. The brush supports up to 32 control
  points on a mesh without shape keys. Repeated passes within one stroke use
  the strongest contribution at each vertex.
- **Weight paint** sets an existing unlocked group's weight. A nonzero radius
  spreads a dab around the chosen vertex in mesh-local units. Normalization
  preserves locked weights and fails if no unlocked group can absorb the
  remainder. Bound meshes use deform bone groups only.
- Use single-user local meshes under the 150,000 vertex, 400,000 edge and
  600,000 loop limits. Shape keys block topology changes. Inspect custom
  normals after changing topology. Applied indices can change after a repair.

### Rig and contact

Choose an armature in the scene selector, then **Rig**. Pick a bone and an
independent object to drive its tip with IK. Set the chain length and strength.
FK mutes Studio's IK constraints. Inspect the transition before keying.
Planting pins the tip at its current world position using an empty and a
keyed influence range. Include the current frame. Each bone has one managed
range of 2–3,600 frames. Plant on a single-user action without drivers or NLA
tracks before moving it into a layer.

Select an unlocked static prop to attach it to an armature bone, with a local
offset and rotation in degrees. Release preserves its current world transform
when representable. On a skinned mesh with one armature modifier, toggle
volume preservation to evaluate joint deformation in Blender.

Select a second mesh for a current-frame contact check. For smaller meshes,
Studio also tests triangle intersections. Bounds can overlap without contact.
Separation moves an independent static mesh along a chosen world axis or
the shortest axis that clears the evaluated bounds. Inspect the result through
the animation. This is a one-frame correction.

### Motion

Key at least two frames and use **Motion** to push a compatible active action
to Blender's NLA stack. Adjust influence and blend mode, mute, duplicate or
remove a simple layer. A duplicate starts muted. Add a location correction
with start, peak and end frames on axes keyed by an existing Replace layer.
More complex strips remain read-only. Up to 32 tracks are supported.

With sampled playback, enable onion skins to see earlier and later poses.
Motion trails sample the visible surface center at up to 49 frames. Inspect
up to 64 visible mesh primitives at once. Onion skins are limited to 60,000
vertices and 360,000 indices. Use the frame controls to scrub the result.

### Shader

Select a mesh and choose the material slot to replace. **Shader** builds a new
Principled material. Choose checker, noise or linear gradient, then adjust
the two-color ramp and mapping scale. Toggle links to base color, roughness
and bump. The local GPU preview approximates Blender's noise and bump.
**Apply shader** assigns a new graph to the object. It does not convert
arbitrary existing shader networks. Verify the result in Blender before export.

### Capture

Select an armature and open **Create → Capture**. Choose an offset and
0.4–10 seconds from a local reference video up to 1 GiB. The owner chooses
the file. Local pose detection samples one person at 15 Hz. Only the derived
track goes to the temporary Blender link. On a new Windows machine, run
`py -3.13 tools/pose/setup.py` once from the Zero source directory to download
the verified pose model and install its libraries in a user-local environment.

Check the pose preview, heading, smoothing and bone assignments before applying.
The clip must fit inside the timeline. Move any active action into a layer in
**Motion** first. Capture writes in-place FK rotations to a new NLA strip.
It assumes unmapped parents are at rest. Inspect contacts and correct sliding
afterward. Root travel, fingers and facial expressions need separate animation.

### Reference playback and retargeting

Open **Reference** on the viewport to pick an image or a muted local video.
Use the split view to compare complete frames. The overlay mode has adjustable
opacity. The reference follows the animation frame, speed, play, pause, scrub
and loop controls. Offset selects the video time in seconds at the start of
the Blender timeline. The frame buttons and arrow keys step one frame.

A task can work directly with local media through `zero_blender`. The desktop
picker is independent of this workflow. Paths resolve from the task folder.
For example, first extract poses, then compare the corresponding animation.

```json
{"op":"reference","params":{"action":"extract","path":"references/turn.mp4","offset":2.0,"duration":4}}
```

```json
{"op":"reference","name":"Body","frame":26,"angle":"front","params":{"action":"compare","path":"references/turn.mp4","offset":2.0,"rig":"Rig","mode":"overlay","opacity":0.4}}
```

Set `mode` to `side` for a left reference and right preview, or pass an
explicit `seconds` for a source timestamp. Each task's extraction stays
in its own session folder. After extraction the same video can return
per-bone 3D angular error, signed depth difference and visibility. Depth
uses normalized limb directions and the model's estimated world points.
Use `heading` to align the character with the recorded subject.

Use `study` on the destination rig with tool `capture` for video or
`retarget` with `params.source` set to another armature. Inspect the
suggested mapping and pass the token to `create` with action `retarget`.
For rig transfer, `mapping` maps source bone names to destination bone
names. The transfer samples evaluated rotations and compensates for rest
orientation and bone roll. The result is an editable NLA strip.

### Evaluate

Select a mesh, then choose another visible mesh in **Create → Evaluate**.
**Match silhouette** compares outlines against a reference. **Reduce occlusion**
measures visibility past a blocker. Studio searches a bounded set of translations
and optionally uniform scales within ±25% for matching. Review front, side and
top projections and scores before choosing **Apply and verify**.

These measurements cover the two opaque meshes at the current frame. They omit
lighting, shading and other occluders. The limit per mesh is 120,000 vertices
and 180,000 triangles. Applying requires an editable, unlocked, static source
without a parent. Blender rechecks both meshes and rolls back a correction
if the measured gain falls short.

### Agent access

Open a linked task and use `zero_blender` from a fresh turn. With **Live edits**
enabled, the agent can inspect, change and verify a scene directly. For example,
an agent correcting an emblem can start a front view of the shirt, move the
emblem, inspect the returned images and correct its placement in the next call.
The owner can keep working in a different view.

1. Start with `{"op":"inspect"}`. Read the live flag, permission epoch,
   assigned objects, project direction, design decisions and surface notes.
2. Use `study` with a name and one of `modeling`, `rigging`, `layers`, `shader`,
   `capture`, `evaluation`, `physics`, `curves` or `retarget`. Pass the target
   element, bone or other settings in `params`. Use the returned token,
   object stamp and action guide for a `create` request.
3. For transforms, materials, modifiers and keys, use `edit` with the
   object's name, stamp and an edit. A plain `edit` or `create` sends a
   proposal for review. For immediate changes use `apply:true` and the
   inspected `epoch` in a writable Build task with Live edits enabled.
4. A completed Live operation returns the changed scene details and two
   image blocks in order, before then after. Both share the same framing.
   Start a stream first to choose the lens, frame and shading. If a preview
   fails, the reply identifies the missing image. Inspect the result before
   taking any further action.

Batch several changes with the initial stamps in a single call. The bridge
checks every target first, runs the items in order and updates the GLB once.
The example below uses placeholder stamps and an epoch from inspection.

```json
{
  "op": "batch", "apply": true, "epoch": "current-epoch",
  "items": [
    {"op":"edit","name":"Emblem","stamp":"initial-stamp","edit":{"kind":"location","value":[0.04,0,0.12]}},
    {"op":"edit","name":"Emblem","stamp":"initial-stamp","edit":{"kind":"scale","value":[0.95,0.95,0.95]}}
  ]
}
```

A batch accepts up to 64 edit or create operations. Channel changes unwind
in reverse order if a step fails. Headless Blender saves an editable copy
before structural writes and reloads it on failure. A topology change can
invalidate the next step's indices and token. Study the new mesh before
using its indices again. For an interrupted structural edit in an attached
window, check Blender and its recovery checkpoint before continuing.

### Private cameras and playback

Use `view` for a single observation and `stream` for ongoing frames.
The following examples are independent tool calls.

```json
{"op":"view","name":"Body","angle":"front","frame":24,"params":{"shading":"lit","resolution":1536,"denoise":true,"samples":16}}
```

```json
{"op":"view","name":"Body","params":{"action":"angles","resolution":512,"shading":"textured"}}
```

```json
{"op":"stream","name":"Rig","angle":"iso","params":{"action":"start","loop":[1,48],"fps":6,"step":2,"resolution":384}}
```

```json
{"op":"stream","params":{"action":"read","count":4}}
```

The stream samples Blender continuously. Read returns the latest frame or
a strip of recent frames, sequence number, timestamps and actual frame
numbers. A slow render skips deadlines. Each task has its own selection,
camera, buffer and playback cursor. Use `configure` to change them, `snapshot`
to inspect a specific frame, and `stop` to finish. Use `loop:false` with
a frame to hold a pose. The ring keeps up to 12 frames within 8 MiB per
task. Solid previews are the fastest. Textured uses neutral illumination.
Lit uses Cycles scene lighting. A single preview can be up to 2,048 px
on its longest side, with streams up to 1,024 px. The camera angle uses
the scene camera and the full scene.

Set `monitor:true` on a stream to include motion issues with each read.
Pass a settings object in `monitor` to choose the rig, feet, hips or meshes.
The checks cover the sampled frames in the recent buffer. Use `motion` to
inspect a longer range and get a front and top trajectory plot, world XYZ
joint positions, affected frames, peak, object or bone, and severity.

```json
{"op":"motion","name":"Rig","params":{"start":1,"end":48,"step":1,"feet":["Foot.L","Foot.R"],"hips":"Hips","meshes":["Body","Coat"]}}
```

Motion checks sample up to 120 frames. Edge crossings can miss enclosed
meshes or intentional contact. Sliding uses the foot travel during
estimated contact. Balance measures the hips projected onto the support
area. Inspect the flagged poses visually, especially for jumps and leans.

Use `selection` for multiple mesh names, an armature or a parent empty.
Set `orbit` to yaw and pitch in degrees, `pan` to an XY pair and `zoom`
to a factor. Pass a returned `lens` to reproduce framing, or use
`refit:true` to frame the target anew. Attached Blender windows delegate
private playback, animation measurements and Cycles to a separate background
observer. It snapshots the editable scene on demand and refreshes after edits.
Large files may take longer to copy. The user's active camera, selection,
playback cursor and viewport stay independent.

### Editing geometry, materials and physics

Use `study` for the current element, node sockets or simulation settings.
Each tool returns supported actions and the token to pass to `create`.
Mesh edits use local XYZ. Use `vertices` with rows of index, X, Y and Z,
or use a `brush` operation with a radius, strength and falloff. For topology
edits, inspect the new indices after applying. Use shader `nodes` to add,
link, set, unlink or delete nodes in one operation. Socket identifiers
disambiguate duplicate labels. Use `physics` for cloth, hair, collisions,
soft bodies and rigid bodies. Inspect subsequent frames with a private
stream to see the effect of a simulation.

### Checkpoints and design history

`checkpoint` with `params.action` set to `save` takes an editable Blender
snapshot. Use `list` to find a version and `show` with its `version` ID to
see the saved image. The owner can use `restore` with the same ID, Live
edits, `apply:true` and the current epoch in a background session. The
saved geometry, shaders, armatures and animation replace the working
scene. Inspect again for a fresh scene ticket. Use **Branch** when opening
a checkpoint from a different branch.

Use `memory` with `params.action` set to `list` or `show` to retrieve designs
and their decision notes across sessions. Use `save` with a label, note
and optional `view` settings for a candidate render. Preserve the difference
between a suggestion and the user's decision. An owner task recording a
decision supplies `userDecision:true`, a note and an explicit `approved` or
`rejected` status. Inspect also reports surface pins with posed world XYZ,
surface normals when available, triangle indices and barycentric weights.

### Locks and Python

Use `{"op":"lock","epoch":"current-epoch","params":{"action":"acquire","names":["Rig","Cape"],"seconds":180}}`
to hold a group during several calls. Use `list` to inspect locks and
`release` with names, or omit names to release all your locks. Locks expire
automatically. The bridge checks protected objects, assignments and other
agents' locks, including shared materials, armatures, modifier targets and
other referenced Blender data. Unrelated work can proceed concurrently.
Blender serializes the actual writes on its main thread.

The full-access owner can run Blender Python with Live edits enabled.
Python requires an exclusive scene with no protected objects, other
assignments or competing locks. Use only trusted code. It has the owner's
local filesystem and OS access. The separate Blender process isolates
scene changes. It cannot undo external side effects such as writing files.
Assign `result` for structured output or use `print`.

```json
{"op":"python","apply":true,"epoch":"current-epoch","params":{"code":"import bpy\\nresult = [o.name for o in bpy.context.scene.objects]","publish":false}}
```

Use `publish:false` to inspect a copy. Publishing replaces the editable
headless scene only after the script succeeds. Use a headless branch to
publish changes from an attached desktop project. Checkpoint before
long-running changes and inspect again afterward, since data IDs and
property undo history can change. The original project file stays in place.

## Preview in Godot

Choose **Godot → Validate preview** to test the current GLB in a temporary,
headless Godot 4 project. If detection fails, set `ZERO_GODOT_EXE` to the
full executable path. Validation checks mesh presence, animation track targets
and finite transforms at up to 25 samples per clip, with up to 64 clips.
Gameplay behavior and rendered appearance still need review in the game.

**Choose project and link** adds a new `res://ZeroStudio_<id>/` folder to
a project previously opened in Godot. Select its `project.godot`, then
instance the generated `Studio.tscn` inside your local debug scene. Zero
leaves the project settings and existing scenes untouched. Use **Update
preview** or enable automatic updates while the panel is open. Updates wait
1.2 seconds for edits to settle and validate the model before publishing.

With a debug game connected, play or hold a clip at the Studio frame, or use
**Use game frame** to bring the game position back to Studio. **Unlink**
stops the relay and keeps the generated scene. A new link gets its own folder.

### Inspect a running scene

In a full-access task rooted at a Godot project, `zero_blender` can inspect
gameplay even without a Blender connection. A linked task can also specify
a workspace subfolder in `params.project`. These actions run the project's
scripts. Use them only with trusted projects. Game scripts can write their
usual settings and saves. Each request starts a fresh run.

```json
{"op":"godot","params":{"action":"preview","scene":"res://main.tscn","frames":45,"inputs":[{"frame":2,"action":"move_forward"},{"frame":30,"action":"move_forward","pressed":false}]}}
```

Omit `scene` to use the main scene. The reply includes the current camera,
node paths, transforms, animation state, character velocities and a PNG.
`filter` restricts reported nodes by path. Use `inspect` for headless data
only. On Windows, `preview` renders on a private desktop. The linked
relay also accepts `status` and `control` with clip, time and playing.

## Collaborate with agents

1. Connect Blender and open **Review** in the viewport toolbar. New links
   default to **Review first**. This keeps changes pending until you select
   **Apply**. Use **Protect** to exclude the selected object from direct agent
   edits. Protection applies to the target object. A parent transform can still
   affect where its children appear.
2. For parallel work, create a task for each specialist in the same project.
   Choose **Share scene with task** in the owner's collaboration panel. Give
   each task its own brief, such as posing the character and adjusting props.
   Or choose **New specialist**, select a role and write a brief. **Create
   and share** prepares a task with a draft. Open the task to review and send it.
   The selected free, unprotected object is assigned to the new task. You can
   change roles and assignments in the owner's panel. A role describes the
   work. Object assignment restricts direct agent writes to the assigned task.
   Unassigned objects are shared. Protection takes priority. Agents can use
   `inspect` with `mine: true` to list their own targets.
   A guest task can watch, navigate and annotate the shared view. Use **Back
   to owner** to manage permissions, history and proposals. Sharing gives
   the invited task's agent access to the scene, including visual inspection.
3. Start a new turn in each linked task. The agent uses `zero_blender` through
   Zero's native tools or local MCP bridge. Plan and read-only tasks can inspect.
   Use a writable Build task for changes. **Live edits** allows all linked
   writable agents to apply supported edits to unprotected objects. Closing
   the panel leaves this permission active.
4. Use **Pause live agent edits** to return to review. Pausing, protecting or
   changing membership invalidates queued writes. An operation that has
   already begun can finish. Choose **Steer current turn** in the relevant
   task's composer to redirect work. Use the task's stop control to cancel it.
5. Open **Session history** to undo a specific Studio edit. Undo checks the
   affected property or animation channel, preserving unrelated changes. If
   the property has changed, inspect the conflict in Blender. The last 64
   structured edits are held in memory. Switching scenes or view layers,
   reloading a file or disconnecting resets history and sharing. Save your work
   before disconnecting. Manual Blender edits and legacy selection, frame
   and material commands are outside this history.

### Watch work on the canvas

Open **Pins and activity** in the lower left. Select a collaborator there to
follow their target. Cursor arrows let clicks pass through to the mesh. Click,
orbit, pan, zoom or switch windows to stop following. Labels distinguish proposals,
in-progress operations, successful edits, failures and external reports.
The cursor glides between sampled targets and follows reported strokes. It
represents tool activity, not a recording of someone’s mouse. Reduced motion
skips interpolation. Mesh targets use the original cage, and bone endpoints
use the sampled pose. Unavailable targets may show only an object box.

Markers expire after 30 seconds. **Show edit trails** keeps completed edits
and external reports visible at their recorded world positions within a rolling
window of 64 activity events for this scene session. Positions stay fixed as
you scrub or change the model. Open **Recent edits** for names and frame
numbers. Hiding trails leaves the activity history intact.

### Report work from Blender Python

For a script in an already attached Blender window, use
`trace = bpy.app.driver_namespace["zero_trace"]`. For an independent Blender
process, the owner can select **Link Python script** in **Pins and activity**.
Open the same saved file and scene, and paste the two setup lines at the
start of the script. The owner’s agent can also retrieve the setup path with
`zero_blender inspect` while this option is enabled. Guests only receive the
reported activity.

The external helper samples object changes when Blender evaluates the scene.
For accurate paths or a specific bone, report world coordinates explicitly.
For example, after the external setup, run the following with a mesh selected.

```python
import bpy

try:
    obj = bpy.context.object
    path = [obj.matrix_world @ v.co for v in obj.data.vertices[:3]]
    trace(obj, path, kind="brush", radius=0.02, detail="Paint weights")
finally:
    trace.close()
```

Use `trace(rig, bone="Hand.L", detail="Pose")` for a pose bone. Supply 1–64
points per call. Close only the reporter you attached yourself. **Disconnect
script** removes its temporary folder. Reconnect after changing scenes.
A report does not modify the linked model or verify a script’s results.
Independent processes must opt in. Zero cannot observe arbitrary Python code.

### Coordinate specialists

In **Collaboration and history**, choose **New specialist** and **Create for
workflow**, or add an already linked specialist. Each guest gets one step.
Choose earlier steps as prerequisites and add approval gates as needed.
**Start workflow** launches independent turns together, even while unrelated
tasks are busy or waiting for approval. Each dependent turn receives a bounded
handoff from its prerequisites.
A reviewer uses a read-only task and requires approval of its report.
Approving a report leaves any pending scene proposals for separate review.

**Pause dispatch** holds future steps. Use the individual task to steer or
stop a running agent. A changed scene, sharing policy or task can block
dispatch. Check the task before replanning. The plan lasts for this app
session and continues when the panel closes. Task conversations persist.

**Pins** shows recent tool activity for each linked task, including proposals.
An agent cursor marks its target in the preview. Choose the agent in **Pins
and activity** to follow its target and supported inspection angle.
Markers expire after 30 seconds. Camera renders have no matching orbit view.

### Workflow templates

Open **Workflow templates** with an empty plan to choose a preset or a
saved project template. Link a different task for each listed role. Set the
goal and load the draft. Check the expanded briefs and handoff gates before
starting. Loading a template never starts agents or changes their permissions.

To make a reusable template, build a draft and save it under a unique name.
Use `{object}`, `{scene}`, `{file}`, `{frame}` and `{goal}` in briefs for
values that change between runs. Only the owner can manage the library.
Up to 32 templates per project retain roles, briefs, prerequisites and
approvals. Task identities, permissions and previous results stay out of the
library. Clear the draft to load another template or delete a saved one.

### Project direction and surface notes

On a connected scene the owner can open **Project memory** in the header.
Save up to 4,000 characters of style, character and asset guidance. Studio
stores it locally per project and includes it in specialist briefs and the
first page of agent inspections. Treat these notes as shared with linked agents.

Use **Pins** and **Place surface pin** to click a triangle and write a note.
The pin tracks that surface through motion, skinning and deformation. Locate
returns to the saved playback frame. Draft adds the note to the composer.
The owner can delete any pin. Guests can delete their own. Up to 128 pins
are stored per source and scene within the project. A new file path or a
different checkpoint has its own pins. Topology changes can invalidate them.
Agent inspections include up to eight recent notes matching the object filter.

### Direct the work

**Add selection to draft** includes the active mesh details. The camera adds a
PNG. **Annotate viewport** freezes the image and lets you pin, draw or point
with arrows. **Add to draft** saves numbered pins that hit a visible live
mesh as surface notes before attaching the image. Pins on the background
or on a comparison's non-live side are labeled image-only. Drawings and
arrows stay on the image. Review the draft before sending.

On the first object page of `zero_blender inspect`, match `surfacePins`
by `marker`, mesh name and frame. `worldAtCapture` is the Blender XYZ point
at that frame. Triangle indices and weights refer to the GLB preview.
Selection and ownership filters do not hide pins. Pass `nextPinOffset` as
`pinOffset` for older notes. Previous image-only annotations have no saved
surface data. Recapture them in the linked scene.

Try asking for three labeled color variants on a single-material mesh. Select
a variant to compare the current view on the left with the candidate on the
right. The preview changes no source data. Applying one retires its siblings.
Agents can propose two to four alternatives per set. Split previews support
simple material colors, metallic and roughness settings and unskinned
top-level transforms in static previews.
Other changes are described numerically for review.

### Edit and verify

- Select a mesh or armature in the tree, expand **Transform & keys**, choose
  the object or a bone, and edit local XYZ values. Rotations are degrees.
  Apply a pose or insert, replace or remove a key. Use the arrows to visit
  neighboring keys. Check the Blender frame before keying. Scene playback
  and scrubbing in the Zero preview are local until you choose **Go**.
- Agents can inspect objects, pose bones and key times, edit transforms,
  set single-user material colors, roughness and metallic values, and add
  adjustable bevel, solidify, subdivision, array, smooth, decimate or
  wireframe modifiers, or an X-axis mirror. Key edits support simple
  single-user actions. Use Blender for locked, driven or NLA channels,
  shared materials and advanced modifier settings. Keep Blender in Object
  Mode with playback paused while writing.
- Open **Inspect motion and rendering** to choose the angle, resolution,
  shading and frame for a single preview or a six-angle contact sheet.
  **Analyze** measures the motion of an object or bone over up to 24
  sampled frames. Choose another mesh for contact checks. Use **Add
  results to draft** to share them. Agents receive the same measurements
  from `diagnose`. Sampled segment hits and endpoint distances can miss
  clipping.
- Agents work concurrently. Blender commits one command at a time and
  checks the target's version before writing. A stale target requires
  inspection again. Polls send changed object rows when the viewer has the
  previous revision. Missing a revision triggers a full catalog refresh.
  Existing sampled playback supports frame changes without re-exporting.
  Geometry or animation changes can still require a new GLB export. If the
  preview fails after an edit, refresh and inspect before retrying.
- The tool uses the owner's existing connection. The owner controls
  scene sharing and live permissions.

## Runtime

Blender Studio uses the native desktop app. No prototype server, Node
installation, CDN or separate add-on is required at runtime. On Windows,
Zero searches the standard Blender Foundation installation directory.
To choose a specific build, set `ZERO_BLENDER_EXE` to the absolute
blender.exe path before launching Zero. Tested headlessly with Blender 5.3.1.

The renderer and model loader load only on demand. Preview transfers use
binary IPC. The initial GLB/VRM import limit is 128 MiB and the sync preview
limit is 256 MiB. Blender exchanges bounded actions and snapshots through
a temporary local folder. Only open trusted projects. Zero disables Blender
auto-execution when starting a new process. Existing sessions keep their
own settings.

For headless verification run `cargo test -p zero studio::tests::roundtrip -- --ignored`
and `bun run test src/studio/Studio.test.ts`.
