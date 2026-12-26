# i7mesh architecture

How the program is put together, where things live, and the contracts between the parts.
How far it is in [STATUS.md](STATUS.md); the existing
file format is in [FORMAT.md](FORMAT.md).

## Shape

```text
             mouse, keyboard        scripts, tests, MCP
                    |                       |
                    v                       v
              +-----------+   ui.*    +-----------+
              |  mesh-ui  |<----------|  mesh-app |  window (eframe) or headless (offscreen)
              |  Shell    |<----------|  Driver   |<--- control protocol <--- mesh-mcp
              +-----------+ command.* +-----------+     (mesh-control)
                    | Shell::dispatch(CommandCall)      the only way in
         +----------+-----------+
         v                      v
   shell commands          mesh-scene Engine -----> mesh-ops -----> mesh-topology -> mesh-core
   files, cameras,         document, selection,     pure edits      PolyMesh
   panes, tools            undo, sessions
         |
         +--> mesh-store (files, profile)     +--> mesh-view (cameras, renderer, picking, gizmos)
```

Rules that keep it whole:

1. **One command layer.** Menus, keys, shelves, option boxes, the outliner, the channel box, the
   protocol and tests build a `CommandCall` and give it to `Shell::dispatch`. No widget changes the
   document itself. Interactive edits use an `Engine` session around the same commands.
2. **One description.** `CommandSpec` holds label, help, parameters, needs and support. Menus,
   option boxes, tooltips and `command.list` are generated from it.
3. **Honest status.** Every unfinished thing has an entry in a `support()` function next to its
   implementation. While that says `Planned("reason")`, everything above it is disabled and shows
   the reason. Whoever implements it changes the entry to `Ready`; nothing else has to change.
4. **One interface.** Windowed and headless run the same `Shell::ui` and the same renderer.
5. Lengths are metres and `f64`, angles radians inside and degrees in JSON, +Y is up, right-handed.
   Float conversion to `f32` happens in the renderer only, relative to the camera.

## Areas

| Area | Files |
|---|---|
| Geometry | `crates/mesh-core`, `crates/mesh-topology`, `crates/mesh-ops` |
| Scene and document commands | `crates/mesh-scene` (`src/commands/*.rs`) |
| Files | `crates/mesh-store`, `fixtures/`, `docs/FORMAT.md` |
| View: cameras, drawing, picking, manipulators | `crates/mesh-view` |
| Interface and shell commands | `crates/mesh-ui` (`src/commands.rs`) |
| Program, protocol, MCP, end-to-end tests | `crates/mesh-app`, `crates/mesh-control`, `crates/mesh-mcp` |

Files of `mesh-ui`: `shell.rs` (state, dispatch, frame), `commands.rs` (shell commands), `menus.rs` (menu
tree), `menu_bar.rs` (menus and palettes), `option_box.rs`, `keymap.rs`, `input.rs` (key routing),
`viewport.rs` (pane drawing and gestures), `extend.rs` (double clicks), `hotbox.rs`, `radial.rs` (marking menus and
context lists), `scrub.rs`, `shortcuts.rs`, `prefs.rs`, `icons.rs`, `workspace.rs` (panes and layouts), `tools.rs`,
`outliner.rs`, `channel_box.rs`, `shelf.rs`, `toolbox.rs`, `status_bar.rs`, `dialogs.rs`, `buttons.rs`,
`widgets.rs` (registry), `query.rs` (protocol state), `theme.rs`.

## Public interfaces

The code has the details; this is the map. All of these exist and compile.

**mesh-core** `VertexId EdgeId FaceId CornerId` (`u64`, never reused inside a shape), `NodeId ShapeId
DocumentId` (UUID), `ComponentId`, `ComponentKind`, `Aabb`, `Ray`, `Axis`, `Transform`, `Support`,
`units::{LengthUnit, ValueEdit, parse_length, parse_angle_deg, format_number}`; glam's `f64` types.

**mesh-topology** `PolyMesh` (cheap to clone, ids sorted and stable), `Adjacency`, `triangulate_face`,
`check` (hard rules), `validate` (diagnosis), `stats`. Walks: `edge_loop edge_ring shell_faces
boundary_edges grow shrink convert perimeter_edges shortest_path vertices_of`; `support(Walk)`.

**mesh-ops** Pure functions `(&PolyMesh, what, parameters) -> Result<OpOutput, OpError>`. `OpOutput` has the
new mesh, an `IdMap` from old to new components, what to select, and notes; a note with `warning` means that
something broke or did not happen as asked. `Primitive::build`;
`support(Op)`.

**mesh-scene** `Document`, `Node`, `Payload`, `Shape`; `Selection`, `SelectMode`, `SelectOp`;
`CommandSpec`, `ParamSpec`, `CommandCall`, `Targets`, `CommandOutcome`, `CommandError`; and

```rust
impl Engine {
    fn run(&mut self, call: &CommandCall) -> Result<CommandOutcome, CommandError>;
    fn availability(&self, id: &str) -> Availability;
    fn begin_session(&mut self, kind: SessionKind, call: CommandCall) -> Result<(), CommandError>;
    fn update_session(&mut self, params: Map<String, Value>) -> Result<(), CommandError>; // totals
    fn commit_session(&mut self) -> Result<CommandOutcome, CommandError>;                 // one undo entry
    fn cancel_session(&mut self);
    fn document(&self) -> &Document;    // with the preview
    fn committed(&self) -> &DocState;   // without it; this is what is saved
    fn load_document(&mut self, doc: Document, on_disk: bool);
    fn mark_saved(&mut self);
}
```

**mesh-store** `load(path) -> LoadReport`, `save(&Document, path) -> SaveReport`, `export_obj`, `export_stl`,
`encode_polygon`, `decode_polygon`, `object_digest`, `Profile`; `support(Feature)`.

**mesh-view** `Camera`, `View` (all screen and world conversions), `ViewportRenderer::render(device, queue,
&ViewTarget, &FrameInput)`, `pick_at`, `pick_rect`, `OverlayPrim`, `Gizmo::{hit_test, handle_anchor, geometry,
begin_drag}`, `Drag::update`; `support(Feature)`. No egui widgets.

**mesh-ui** `Shell::{dispatch, availability, ui, take_requests, profile, apply_profile, locate, *_dto}`,
`widgets::all`.

**mesh-control** `Method`, `Request`, `Response`, `ControlError`, the `*Dto` types, `Client`.

**mesh-app** `Headless::{new, call, image, serve}`, `WindowApp`, `Driver`, `Settings`, `serve`. Builds both
programs, `i7mesh` and `i7mesh-mcp`.

**mesh-mcp** `Server::handle(line)`, `Launch`, `main`. Every tool is an entry in `tools.rs` that turns its
arguments into a `Plan`; `server.rs` carries plans out over a `Client`.

### Adding a command

1. Write the operation and set its `support()` entry.
2. Add a `DocCommand` to the table in `mesh-scene/src/commands/`, or a `ShellCommand` to
   `mesh-ui/src/commands.rs`: id, label, help, parameters, needs.
3. Add `Run("the.id")` to `mesh-ui/src/menus.rs`, and a key to `keymap.rs` if it deserves one.

The option square, help line, disabled reason, protocol and MCP access follow from that. Command and
widget ids are stable: scripts, shelves and key maps store them.

### Manipulators

`viewport.rs` hovers, drags, commits and cancels whatever `Gizmo` provides: `hit_test` on hover and press,
`begin_drag`, `Drag::update` with pointer positions, then `tools::drag_call` makes `transform.move`, `rotate`
or `scale` with totals in a drag session. Handles are the widgets `pane.<id>.gizmo.<handle>`, so a test drags
them like anything else.

## Control protocol

JSON lines: one request per line, one response per line, in order. Version 1. The types in
`mesh-control/src/message.rs` and `dto.rs` are the definition; unknown methods and parameters are errors.

```text
-> {"id": 1, "method": "command.run", "params": {"command": "create.box", "params": {"width": "40 mm"}}}
<- {"id": 1, "result": {"message": "Create Box1", "changed": true, "created": ["..."]}}
<- {"id": 1, "error": {"code": "bad_parameter", "message": "..."}}
```

| Method | Parameters | Result |
|---|---|---|
| `hello` | | protocol, version, mode, adapter |
| `command.run` | command, params, targets | message, changed, created, notes, data |
| `command.list` | prefix | every command with parameters, shortcuts, enabled, reason, implemented |
| `session.begin` `.update` `.commit` `.cancel` | as `command.run`; params | the session; on commit the outcome |
| `scene.get` | | nodes in outliner order, unit, file, dirty (includes a preview) |
| `mesh.get` | node | vertices, edges, faces, area, volume, closed |
| `selection.get` `history.get` | | |
| `ui.state` | | panes and cameras, tool, open windows, status and help line |
| `ui.widgets` | prefix, label | id, label, kind, rect, enabled, reason, `covered_by`, value of what is on screen |
| `ui.locate` | at | x, y in points |
| `ui.pointer` | action, at, to, button, modifiers, steps | actions `move press release click double_click drag` |
| `ui.scroll` `ui.key` `ui.text` | at, lines / key, action / text; modifiers | input results return the status line |
| `ui.step` `ui.resize` | frames, seconds / width, height, pixels_per_point | resize is headless only |
| `screenshot` | widget, path | PNG as base64, or written to a file |
| `shutdown` | | |

A *place* (`at`, `to`) is one of `{x, y}`; `{widget, anchor}`; `{pane, world: [x, y, z]}`;
`{pane, node, vertex | edge | face}`; each with an optional `offset` in points. A place on a mesh can still be
hidden behind something; picking then hits what is in front. A widget that lies under a window or menu says so in
`covered_by`, and pointing at it without an `offset` fails with `not_visible` instead of hitting what covers it.

A line that is not text or not JSON is answered with `parse`, and the conversation goes on. An edit begun with
`session.begin` ends with the connection that began it; until then Escape in the window cancels it and Enter
commits it.

Widget ids are listed at the top of `mesh-ui/src/widgets.rs`. Common ones: `menu.create`,
`item.create.box`, `item.select.mode:face`, `option.create.box`, `options.create.box.field.width`,
`options.create.box.apply`, `tearoff.create`, `palette.item.create.box`, `pane.persp`, `divider.0`,
`outliner.Box1`, `channel.tx`, `dialog.unsaved.discard`, `status.message`.

Error codes: `parse unknown_method bad_params not_found not_visible unsupported internal io`, and from
commands `unknown_command unavailable bad_parameter needs_selection busy scene operation failed`.

An attached or spawned `Client` can have a timeout (`with_timeout`); after one the connection is closed, since a
late answer would be taken for the next one. The MCP server waits 180 s.

There is no network listener. `--control unix:PATH` makes a socket with mode 0600; `stdio` belongs to the
process that started the program. Whoever holds either can write files as the user.

Headless time advances only with frames, so the same requests give the same result. Each request runs its
input one event per frame and then lets the interface settle. In a window the same frames go through
eframe's input hook, and the real mouse and keyboard are ignored while a scripted gesture runs. The window
counts as focused during a gesture and while a script holds a key, so it can stay in the background.

## Running

```sh
cargo run --bin i7mesh                                # window
cargo run --bin i7mesh -- --headless < script.jsonl   # protocol on standard streams, software renderer
cargo run --bin i7mesh -- --control unix:$XDG_RUNTIME_DIR/i7mesh.sock
cargo test --workspace                                # everything; needs a Vulkan driver, llvmpipe is enough
cargo test -p mesh-app --test interface               # tasks through the real interface
cargo clippy --workspace --all-targets
cargo fmt --all                                       # rustfmt.toml sets the line width
```

No test opens a window or touches a display. The end-to-end tests that cover everything at once:
`tests/basics.rs` (each basic task once, with pointer and keys only), `tests/tasks.rs` (whole pieces of work by
hand), `tests/feedback.rs` (mistakes that were once made in what a click, key or message does), `tests/sweep.rs` (every command in every kind of selection, with undo and redo compared; every menu item,
key and shelf button clicked or pressed; random input). `sweep.rs` picks up new commands by
itself. A command that needs a special situation gets a line in its `lead_in`, and one with an unusual
required parameter a line in `example`; the test names those that never ran.

For an agent, register `target/debug/i7mesh-mcp` as an MCP server on standard streams: it starts a private
headless i7mesh, or joins a running one with `--connect SOCKET` or its `attach` tool. See the README.

To try the real window without a desktop, run it on a virtual display of its own, never on the one in use:

```sh
# apt install xvfb
Xvfb :97 -screen 0 1720x1080x24 -nolisten tcp &
env -u WAYLAND_DISPLAY DISPLAY=:97 target/debug/i7mesh --adapter software --profile none --control unix:/tmp/i7mesh.sock
```

## Decisions

- **Default sizes** suit small parts: primitives 20 mm, grid 120 mm from the origin, major lines every
  10 mm in 5 parts. The display unit changes only how lengths are shown and typed.
- **A parameter that is left out** takes the saved option, then the factory default. Create, OK and Apply
  save the options; protocol calls do not.
- **Opening an option box** previews in a draft session and creates nothing. After Apply the preview stays
  off until a value changes, so the result is not hidden under a second copy.
- **A draft follows the selection.** While an option box is open, picking something else shows at once and moves
  the preview there. Freezing the target instead was tried, but then clicks had no visible effect for as long as
  a box was open. Only targets given by name over the protocol stay fixed. A drag in a pane sets the preview
  aside until it ends.
- **The extrude key and button** extrude edges when edges are being picked.
- **In a component mode** a click on another object says how to edit that one and keeps what is picked. A click
  that closes a menu does nothing else.
- **Sizes and distances end at 1000000 km**, and a scale at 0.000001, in both directions. Beyond that nothing useful can be
  shown, typed back or undone. The check covers everything an edit changed, not only what was typed.
- **An edit that changes nothing** says so and is not an undo step.
- **A file changed by another program** since it was opened or saved is not replaced without asking (`overwrite`
  for scripts). Time and size are compared, not the contents.
- **Targets are not a selection.** A command given explicit targets leaves the user's selection alone unless
  it selects something itself.
- **Selecting is not an undo step.** It has its own back and forward history; undo restores the selection
  that belonged to the edit. Cameras have a history per pane, layouts none.
- **Clicks**: plain replaces, Shift toggles, Ctrl removes, Ctrl+Shift adds.
- **Double click** takes the loop of an edge and the shell of a face or vertex. Shift + double click on an edge
  that shares a ring with the only selected one takes the ring; otherwise Shift, Ctrl and Ctrl+Shift mean the
  same as for a click.
- **Shared shapes**: editing an instance edits all of them; `modify.make_unique` separates one. An
  occurrence pinned to a published revision separates by itself on the first edit, and keeps the published
  geometry when an unpinned occurrence of the same shape is edited.
- **Delete** of a vertex or edge removes the faces around it; Ctrl+Delete dissolves instead.
- **A value being typed** is applied before any other command runs, and to the objects it was typed for, whatever
  ends the typing. `Shell::value_field` makes such a field. A refused value stays in the status line.
- **Notes of a command** follow its message in the status line, warnings first and in the warning colour.
- **Keys for a pane** (framing, shading, camera history) go to the pane under the pointer, like the tap of Space,
  and make it the active one. Away from the panes they go to the active one, as menus always do.
- **Numbers** may be sums (`50 mm - 1/8 in`). A sign applies to the whole length after it: `-1 ft 6 in` is minus
  18 inches, and `2 ft - 1 ft 6 in` is 6. There are no brackets or products.
- **While an option box previews**, the status bar counts the components it works on, not what the preview has left
  of them.
- **Quitting over the protocol** is answered first; the window closes one frame later.
- **Typed channels** apply to every selected object; `+=5 mm`, `*=2` work per object.
- **Four pane slots** (`top persp front side`) exist always; layouts only arrange them, so ids and cameras
  survive a layout change.
- **Extra mesh data** the existing format has no place for (hard edges, UVs, id counters) is in a separate
  optional record, `polygon-attributes.v1`, that old readers ignore. See FORMAT.md.
- **Software rendering by default when headless**, so pictures do not depend on the machine's GPU.
- **Settings** are read before the file on the command line is opened and written when the program ends, in a
  window and, with an explicit `--profile`, headless. Sections a version does not know are kept. A file that
  cannot be read is never overwritten. The size of the window is kept, its position is not, because the
  display may be gone.
- **MCP tools refuse to drop unsaved work** of the private copy without `discard: true`. Leaving an attached
  program never ends it. The copy in use ends only when the one from `launch` or `attach` answers; when that
  fails, the tool error has the reason and nothing has changed. `close_app` goes back to the settings the server
  was started with.
- **Both programs come from `mesh-app`**, so that they are always built side by side and Cargo gives the tests
  both.
- **Option boxes open in the corner of the panes that hides least** of the active pane, where the preview is, and
  of other windows.
- **A drag is told in the status line** with its total so far, in the display unit.
- **Wires of dense meshes are drawn fainter** the closer their edges are on screen, so that a small selected
  object still shows its shape.
- **An inset stays on the surface.** Where its outline crosses one crease, the vertex slides along that crease, so
  every face keeps its plane; the border is a little uneven there when the crease meets the outline at two
  different angles. Where more than two slopes meet no single vertex can do that: it goes to the best place on
  the surface, and a note says so. Extrude with an offset works the same way.
- **Bevel width** is measured at right angles to the edge within each neighbouring face. Rounded bevels stay
  smooth; other new creases over 30 degrees become hard edges.
- **Edge loops** also follow the outline of a face with five or more corners, so the rim of a capped cylinder is a
  loop. This goes beyond a plain four-edge rule.
- **Growing** goes through shared faces: one vertex becomes a 3 x 3 patch, and shrinking undoes it.
- **Extrude** moves along the common direction of the region. A whole closed shell is refused with the advice to
  turn off Keep faces together.
- **Insert Edge Loop** takes one edge, or several of the same ring.
- **Merging** keeps the lowest id and moves it to the middle of its cluster; chains of close vertices do not
  collapse into one point. Mirror with welding removes faces in the mirror plane and says so.
- **Dissolve** with cleaning removes every leftover vertex with two edges, also off a straight line.
- **Smoothing** keeps the corners of open sheets; hard edges are rounded like the others.
- **Parent** leaves the children selected. Groups go under the closest common parent, at the place of the first
  object. Copies start unlocked. Names are numbered when taken and may not contain `/`.
- **Duplicate Special** steps along the world axes and turns or scales each object about its own pivot.
- **Saved sets** follow mesh edits: a split face becomes all of its parts. Creation inputs end with the first
  edit, freeze, bake, combine or separate, which say so.
- **Marquee** takes what it touches; a preference makes it take only what it encloses. Locked objects neither take
  clicks nor block them, but can be snapped to.
- **Saving** writes a temporary file, reads it back with all checks, compares it with the scene and only then
  replaces the old file. Records of other programs are kept.
- **Exports** are +Y up. Slicers that expect +Z up show the part lying on its side.
- **Reversed depth** with an infinite far plane; the scene can lie far from the origin.

## Commands

`i7mesh --commands` prints this table; `command.list` has the details. `*` marks required parameters.

| Command | Runs in | Parameters | Now |
|---|---|---|---|
| `create.box` | document | width, height, depth, sub_width, sub_height, sub_depth, axis, position, name | works |
| `create.cone` | document | radius, height, segments, sub_height, cap_rings, axis, position, name | works |
| `create.cylinder` | document | radius, height, segments, sub_height, cap_rings, axis, position, name | works |
| `create.datum` | document | position, name | works |
| `create.disc` | document | radius, segments, axis, position, name | works |
| `create.icosphere` | document | radius, subdivisions, axis, position, name | works |
| `create.pipe` | document | radius, thickness, height, segments, sub_height, axis, position, name | works |
| `create.plane` | document | width, depth, sub_width, sub_depth, axis, position, name | works |
| `create.sphere` | document | radius, segments, rings, axis, position, name | works |
| `create.torus` | document | radius, section_radius, segments, sides, axis, position, name | works |
| `display.grid` | shell | extent, major_every, subdivisions, show_axes, show_minor, show_labels | works |
| `display.grid_toggle` | shell |  | works |
| `document.set_unit` | document | unit* | works |
| `edit.delete` | document |  | works |
| `edit.duplicate` | document | linked | works |
| `edit.duplicate_special` | document | copies, linked, translate, rotate, scale | works |
| `edit.group` | document | pivot, name | works |
| `edit.hide` | document |  | works |
| `edit.parent` | document | keep_world, index | works |
| `edit.place` | document | parent, keep_world, index | works |
| `edit.redo` | document |  | works |
| `edit.rename` | document | name* | works |
| `edit.reorder` | document | index* | works |
| `edit.repeat_duplicate` | document |  | works |
| `edit.repeat_last` | document |  | works |
| `edit.set_locked` | document | locked* | works |
| `edit.set_visible` | document | visible* | works |
| `edit.show` | document |  | works |
| `edit.show_all` | document |  | works |
| `edit.show_last_hidden` | document |  | works |
| `edit.undo` | document |  | works |
| `edit.ungroup` | document |  | works |
| `edit.unparent` | document | keep_world, index | works |
| `edit_mesh.bevel` | document | width, segments | works |
| `edit_mesh.bridge` | document | divisions, twist | works |
| `edit_mesh.collapse` | document |  | works |
| `edit_mesh.connect` | document | segments | works |
| `edit_mesh.cut` | document | path* | works |
| `edit_mesh.detach` | document | keep_together | works |
| `edit_mesh.dissolve` | document | clean | works |
| `edit_mesh.extract` | document | duplicate | works |
| `edit_mesh.extrude` | document | distance, offset, divisions, keep_together | works |
| `edit_mesh.extrude_edges` | document | translate, divisions | works |
| `edit_mesh.fill_hole` | document |  | works |
| `edit_mesh.harden` | document |  | works |
| `edit_mesh.insert_loop` | document | ratio, count | works |
| `edit_mesh.inset` | document | amount, keep_together | works |
| `edit_mesh.merge` | document | distance | works |
| `edit_mesh.merge_to` | document | at | works |
| `edit_mesh.poke` | document | height | works |
| `edit_mesh.slide_edge` | document | factor | works |
| `edit_mesh.soften` | document |  | works |
| `edit_mesh.split_edge` | document | ratio, count | works |
| `file.capture_view` | shell | path, overwrite, scale, grid, pane | works |
| `file.clear_recent` | shell |  | works |
| `file.export_3mf` | shell |  | planned |
| `file.export_glb` | shell |  | planned |
| `file.export_obj` | shell | path, overwrite, unit, selected_only | works |
| `file.export_stl` | shell | path, overwrite, unit, selected_only, ascii | works |
| `file.import_obj` | shell | path, unit | works |
| `file.import_stl` | shell |  | planned |
| `file.new` | shell | discard | works |
| `file.open` | shell | path, discard | works |
| `file.quit` | shell | discard | works |
| `file.save` | shell | overwrite | works |
| `file.save_as` | shell | path, overwrite | works |
| `keys.bind` | shell | keys*, command*, params, instead_of, replace | works |
| `keys.reset` | shell |  | works |
| `keys.unbind` | shell | keys* | works |
| `layout.four` | shell |  | works |
| `layout.single` | shell |  | works |
| `layout.toggle_maximize` | shell | pane | works |
| `layout.two_side` | shell |  | works |
| `layout.two_stacked` | shell |  | works |
| `measure.selection` | document |  | works |
| `mesh.boolean_difference` | document | keep | planned |
| `mesh.boolean_intersection` | document | keep | planned |
| `mesh.boolean_union` | document | keep | planned |
| `mesh.cleanup` | document | distance | works |
| `mesh.combine` | document |  | works |
| `mesh.fill_holes` | document |  | works |
| `mesh.mirror` | document | axis, offset, weld, weld_distance | works |
| `mesh.quadrangulate` | document | max_angle | works |
| `mesh.reverse` | document |  | works |
| `mesh.separate` | document |  | works |
| `mesh.smooth` | document | levels | works |
| `mesh.triangulate` | document |  | works |
| `mesh.validate` | document |  | works |
| `modify.align` | document | mode, x, y, z, to | works |
| `modify.bake_in_place` | document |  | works |
| `modify.center_pivot` | document |  | works |
| `modify.delete_history` | document |  | works |
| `modify.freeze` | document | translate, rotate, scale | works |
| `modify.make_unique` | document |  | works |
| `modify.match_transform` | document | translate, rotate, scale | works |
| `modify.reset` | document |  | works |
| `modify.set_pivot` | document | position* | works |
| `outliner.expand` | shell | open* | works |
| `outliner.rename` | shell |  | works |
| `panel.toggle` | shell | panel* | works |
| `preferences.set` | shell | handle_size, snap_follows_grid, snap_step, rotate_step, scale_step, marquee_encloses, navigation, hotbox_delay, marking_delay, scrub_speed | works |
| `project.browse` | shell |  | planned |
| `project.connect` | shell |  | planned |
| `project.promote` | shell |  | planned |
| `project.save_to_server` | shell |  | planned |
| `select.all` | document |  | works |
| `select.back` | document |  | works |
| `select.border` | document |  | works |
| `select.clear` | document |  | works |
| `select.convert` | document | to, contained | works |
| `select.delete_set` | document | name* | works |
| `select.edge_loop` | document |  | works |
| `select.edge_ring` | document |  | works |
| `select.forward` | document |  | works |
| `select.grow` | document |  | works |
| `select.hierarchy` | document |  | works |
| `select.instances` | document |  | works |
| `select.invert` | document |  | works |
| `select.load_set` | document | name*, op | works |
| `select.mode` | document | mode* | works |
| `select.perimeter` | document |  | works |
| `select.save_set` | document | name* | works |
| `select.set` | document | items*, op | works |
| `select.shell` | document |  | works |
| `select.shortest_path` | document | by_length | works |
| `select.shrink` | document |  | works |
| `select.similar` | document | by, angle, tolerance | works |
| `select.toggle_mode` | document |  | works |
| `select.uv_mode` | shell |  | planned |
| `select.walk_down` | document |  | works |
| `select.walk_next` | document |  | works |
| `select.walk_previous` | document |  | works |
| `select.walk_up` | document |  | works |
| `shape.set_param` | document | param*, value* | works |
| `shelf.add` | shell | command*, params, text, shelf | works |
| `shelf.move` | shell | index*, by, shelf | works |
| `shelf.new_tab` | shell | name* | works |
| `shelf.pin` | shell | index*, pinned, shelf | works |
| `shelf.remove` | shell | index*, shelf | works |
| `shelf.remove_tab` | shell |  | works |
| `shelf.rename_tab` | shell | name* | works |
| `shelf.reset` | shell |  | works |
| `shelf.show` | shell | shelf* | works |
| `snap.edge` | shell |  | works |
| `snap.grid` | shell |  | works |
| `snap.step` | shell |  | works |
| `snap.vertex` | shell |  | works |
| `tool.handle_size` | shell | factor | works |
| `tool.last` | shell |  | works |
| `tool.move` | shell |  | works |
| `tool.multi_cut` | shell |  | planned |
| `tool.pivot_mode` | shell |  | works |
| `tool.rotate` | shell |  | works |
| `tool.scale` | shell |  | works |
| `tool.select` | shell |  | works |
| `tool.soft_select` | shell |  | planned |
| `transform.edit_channel` | document | channel*, value* | works |
| `transform.move` | document | delta, space | works |
| `transform.rotate` | document | axis, angle, space, pivot | works |
| `transform.scale` | document | factor, space, pivot | works |
| `transform.set` | document | translate, rotate, scale, shear | works |
| `uv.editor` | shell |  | planned |
| `uv.pack` | shell |  | planned |
| `uv.project` | shell |  | planned |
| `uv.unfold` | shell |  | planned |
| `view.camera` | shell | focus, yaw, pitch, height, pane | works |
| `view.frame_all` | shell | all_panes, pane | works |
| `view.frame_selection` | shell | all_panes, pane | works |
| `view.isolate` | shell |  | planned |
| `view.next_camera` | shell | pane | works |
| `view.preset` | shell | preset*, pane | works |
| `view.previous_camera` | shell | pane | works |
| `view.shading` | shell | mode*, pane | works |
| `view.smooth_preview` | shell | level*, pane | works |
| `view.toggle` | shell | what*, pane | works |
| `window.about` | shell |  | works |
| `window.hotbox` | shell |  | works |
| `window.marking_menu` | shell |  | works |
| `window.options` | shell | command* | works |
| `window.preferences` | shell |  | works |
| `window.shortcuts` | shell |  | works |
| `window.tear_off` | shell | menu* | works |
