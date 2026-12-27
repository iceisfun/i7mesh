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
| Updates, packages, releases | `crates/mesh-update`, `scripts/package.py`, `.github/workflows/release.yml` |

Files of `mesh-ui`: `shell.rs` (state, dispatch, frame), `commands.rs` and
`settings_commands.rs` (shell commands), `menus.rs` (menu
tree), `menu_bar.rs` (menus and palettes), `option_box.rs`, `keymap.rs`, `input.rs` (key routing),
`viewport.rs` (pane drawing and gestures), `extend.rs` (double clicks), `hotbox.rs`, `radial.rs` (marking menus and
context lists), `scrub.rs`, `shortcuts.rs` (Hotkey Editor), `prefs.rs` (values),
`preferences.rs` (window), `recovery.rs`, `icons.rs`, `workspace.rs` (panes and layouts), `tools.rs`,
`outliner.rs`, `channel_box.rs`, `merge.rs` (two programs on one profile), `shelf.rs`, `toolbox.rs`, `status_bar.rs`, `dialogs.rs`, `updates.rs` (Help menu,
state of an update), `work.rs` (what is being computed), `relations.rs` (live booleans as the interface shows them), `buttons.rs`,
`widgets.rs` (registry), `query.rs` (protocol state), `theme.rs`.

## Public interfaces

The code has the details; this is the map. All of these exist and compile.

**mesh-core** `memory::Memory`, `VertexId EdgeId FaceId CornerId` (`u64`, never reused inside a shape), `NodeId ShapeId
DocumentId` (UUID), `ComponentId`, `ComponentKind`, `Aabb`, `Ray`, `Axis`, `Transform`, `Support`,
`units::{LengthUnit, ValueEdit, parse_length, parse_angle_deg, format_number}`; glam's `f64` types.

**mesh-topology** `PolyMesh` (cheap to clone, ids sorted and stable), `Adjacency`, `triangulate_face`,
`check` (hard rules), `validate` (diagnosis), `stats`. Walks: `edge_loop edge_ring shell_faces
boundary_edges grow shrink convert perimeter_edges shortest_path vertices_of`; rows (`row.rs`):
`row_between face_loops vertex_loops grow_row shrink_row`; `rim`; `support(Walk)`.

**mesh-ops** Pure functions `(&PolyMesh, what, parameters) -> Result<OpOutput, OpError>`. `OpOutput` has the
new mesh, an `IdMap` from old to new components, what to select, and notes; a note with `warning` means that
something broke or did not happen as asked. `Primitive::build`;
`support(Op)`. `boolean(a, b, b_to_a, kind) -> BooleanOutput` has one `IdMap` per operand; only
`boolean/kernel.rs` knows which solid kernel is behind it. `boolean_watched` takes a `Watch` as well, with which another
thread stops it and sees how far it is.

**mesh-scene** `Document`, `Node`, `Payload`, `Shape`; `Live`, `Cut`, `LiveState`, `LiveReport`; `Selection`, `SelectMode`, `SelectOp`;
`CommandSpec`, `ParamSpec`, `CommandCall`, `Targets`, `CommandOutcome`, `CommandError`; and

```rust
impl Engine {
    fn run(&mut self, call: &CommandCall) -> Result<CommandOutcome, CommandError>;   // to the end
    fn start(&mut self, call: &CommandCall) -> Result<CommandOutcome, CommandError>; // or `pending`, with a JobId
    fn poll(&mut self) -> Vec<WorkEvent>;    // how pending commands ended; never waits
    fn finish(&mut self, limit: Option<Duration>) -> Vec<WorkEvent>;
    fn work(&self) -> Option<Work>;          // what is being computed
    fn cancel_work(&mut self) -> Option<String>;
    fn take_notices(&mut self) -> Vec<Diagnostic>; // about live booleans, found out later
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

**mesh-store** `load(path) -> LoadReport`, `save(&Document, path) -> SaveReport`, `save_copy`, `export_obj`, `export_stl`,
`encode_polygon`, `decode_polygon`, `object_digest`, `Profile`; `support(Feature)`.

**mesh-view** `Camera`, `View` (all screen and world conversions), `ViewportRenderer::render(device, queue,
&ViewTarget, &FrameInput)`, `pick_at`, `pick_rect`, `OverlayPrim`, `Gizmo::{hit_test, handle_anchor, geometry,
begin_drag}`, `Drag::update`; `support(Feature)`. No egui widgets.

**mesh-ui** `Shell::{dispatch, availability, ui, poll_work, finish_work, take_result, take_requests, profile, apply_profile, enable_recovery, end_recovery, rescue,
locate, *_dto}`,
`merge_profile`, `widgets::all`.

**mesh-control** `Method`, `Request`, `Response`, `ControlError`, the `*Dto` types, `Client`, `version`, `BUILD`.

**mesh-update** `Updater::{check, install, cancel, poll, state, progress}` (never blocks; a thread does the work),
`Source`, `Install`, `clean_up`. Knows nothing of the interface.

**mesh-app** `Headless::{new, call, image, serve}`, `WindowApp`, `Driver`, `Settings`, `serve`. Builds both
programs, `i7mesh` and `i7mesh-mcp`.

**mesh-mcp** `Server::handle(line)`, `Launch`, `main`. Every tool is an entry in `tools.rs` that turns its
arguments into a `Plan`; `server.rs` carries plans out over a `Client`.

### Adding a command

1. Write the operation and set its `support()` entry.
2. Add a `DocCommand` to the table in `mesh-scene/src/commands/`, or a `ShellCommand` to
   `mesh-ui/src/commands.rs` or `settings_commands.rs`: id, label, help, parameters, needs.
3. Add `Run("the.id")` to `mesh-ui/src/menus.rs`, and a key to `keymap.rs` if it deserves one.

The option square, help line, disabled reason, protocol and MCP access follow from that. Command and
widget ids are stable: scripts, shelves and key maps store them.

A command that takes long is an `Action::Solve` with two functions: `plan` says what has to be computed (`Inputs`,
meshes and matrices), and `apply` puts the result (`Solved`) into the state. `solve.rs` runs it on a thread.

A command does not have to know about live booleans. `live::tidy` runs after every edit and compares the state before
and after it: a target with another mesh is baked, cutters that are gone are dropped, and what may not happen is refused.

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
| `command.run` | command, params, targets, wait | message, changed, created, notes, data, pending |
| `command.list` | prefix | every command with parameters, shortcuts, enabled, reason, implemented |
| `session.begin` `.update` `.commit` `.cancel` | as `command.run`; params | the session; on commit the outcome |
| `scene.get` | | nodes in outliner order, unit, file, dirty (includes a preview) |
| `mesh.get` | node | vertices, edges, faces, area, volume, closed |
| `selection.get` `history.get` | | |
| `ui.state` | | panes and cameras, tool, open windows, status and help line, `work`: label, step, of, seconds, or null |
| `ui.widgets` | prefix, label | id, label, kind, rect, enabled, reason, `covered_by`, value of what is on screen |
| `ui.locate` | at | x, y in points |
| `ui.pointer` | action, at, to, button, modifiers, steps, pause | actions `move press release click double_click drag`; `pause`: seconds before a press, by default too long for a double click |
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
`outliner.Box1`, `outliner.Box1.boolean`, `channel.tx`, `channel.boolean.cutter.0`, `dialog.unsaved.discard`, `status.message`, `status.update`, `dialog.updates.install`.

A boolean is computed on another thread, but the answer to `command.run` comes with its result or error. With
`"wait": false` it comes at once, with `pending`, and other requests run meanwhile; `work` in `ui.state` is null when it
is done, and `edit.cancel_work` or Escape stops it. Input waits for what it began itself, not for something that was left to
itself before. A live boolean that an edit makes out of date is waited for in the same way, and a failure is among the
`notes` of the answer. In `scene.get`, `boolean` of a target has its state and cutters, and `cuts` of a cutter its targets.
After 150 s a request gives up what it waits for.

Error codes: `parse unknown_method bad_params not_found not_visible unsupported internal io`, and from
commands `unknown_command unavailable bad_parameter needs_selection busy scene operation too_much cancelled failed`.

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

No test opens a window, touches a display or uses the network. The end-to-end tests that cover everything at once:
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

## Releases and updates

**Versions.** The version is `0.1.N`, where N is the number of the workflow run. `I7MESH_BUILD=N` stamps it into both
programs at build time (`mesh-control/src/version.rs`): `--version`, Help > About, `hello`. Without it the version is
`0.1.0-dev`, and such a program neither looks for updates by itself nor replaces itself.

**Packages.** `scripts/package.py [TARGET]` builds `target/dist/i7mesh-<version>-<linux-x64.tar.gz|windows-x64.zip>`: one folder of
the same name with both programs, `README.txt` and `THIRD-PARTY.txt` (from `scripts/third-party.py`). Paths of the build
machine are kept out of the programs. `scripts/package-windows.sh` is the same for a cross build from Linux.

**Workflow.** `.github/workflows/release.yml` tests and packages on Linux and Windows, tries each package (it draws
something, and it replaces programs that run), and then releases both with `SHA256SUMS`. Nobody makes tags. Only the last
job may write, and it runs nothing from the repository. Pull requests run the same without the release. GitHub counts
the runs per workflow file: **renaming it starts again at 1**, so raise the version in `Cargo.toml` to 0.2.0 first.

**Windows is built for `x86_64-pc-windows-msvc`** on Windows, with the C runtime linked in, so nothing else has to be
installed. It is the native target of the system, the one that Rust, wgpu and winit are tested with most, and its programs start with
Microsoft's own startup code. With `x86_64-pc-windows-gnu` a nightly toolchain once made programs that crashed before
`main` on a real Windows 10; it stays for cross builds from Linux.

**An update**, in `mesh-update`:

1. `releases/latest/download/SHA256SUMS` names the newest version, its packages and their checksums. That is one request
   without the GitHub API and its limits. Only HTTPS, also after redirects. A check at the start that gets no answer
   says nothing; one that was asked for gives the reason.
2. The package goes to a hidden folder beside the programs, with a limit on size and time, and has to have the checksum.
3. Only the four known files are taken out, by their exact names inside the one expected folder. Any other name, a path
   with `..`, a link or a second copy refuses the whole package.
4. The new programs are started once with `--version` and have to answer with the new version.
5. The files are swapped, `i7mesh` last. On Linux a rename replaces each in one step. Windows does not let go of a
   program that runs but allows renaming it, so it becomes `i7mesh.old-0.1.56.exe`, and the next start removes it. A
   failure takes everything back; if the process is killed at any point, every program that has its name is whole, old or
   new. Only on Windows, between the two renames of one program, its name is missing for a moment; then
   `i7mesh.old-0.1.56.exe` still starts and puts things right.
6. Restart goes through the same question about unsaved work as closing, and passes on the options and the open file.

A folder that cannot be written to is reported before anything is downloaded. Two programs do not update at once.

The address is fixed in the program. A debug build takes `I7MESH_TEST_RELEASE_PORT`, a port on this computer, for tests with
a server of their own; a release build does not contain it, which `package.py` checks. Headless programs and those
that tests start never look for updates. To try packages with the updater:
`I7MESH_PACKAGES=$PWD/target/dist cargo test -p mesh-update --test package -- --ignored`.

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
- **Double click** takes the loop of an edge and the shell of a face or vertex. Shift + double click on a second
  component takes what lies between the one clicked before and this one: along a loop or across a ring for edges,
  along a loop for vertices, in a row of four-sided faces for faces; on closed rows the shorter way. Direct
  neighbors only give the direction, and the whole loop, ring or row is taken. Ctrl takes the same away. Two edges
  without a common loop or ring add the loop of the second; two faces or vertices without a common row stay as they
  are, with a message. After a whole loop there is no start, so the next Shift + double click adds another loop.
  The second component may have been picked already: the row is taken all the same and other picks stay. Shift takes
  something away only if the whole loop or shell was selected, or if the click before it dropped the first component.
- **The double-click time** is 0.5 s from release to release and a preference (`double_click_time`), for the whole
  program. The clicks of the protocol keep further apart than that unless they are one `double_click` or have a `pause`.
- **Handles do not block double clicks**: a click that does not move one is passed on to what lies below if it is
  part of a double click or has Shift or Ctrl.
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
- **Software rendering by default when headless**, so pictures do not depend on the machine's GPU. One graphics
  instance stays for as long as the program runs: tests make devices on many threads, and the Vulkan loader crashed
  when the last instance went on one thread while another was being made.
- **Settings** are read before the file on the command line is opened. A window writes them a second after a
  change and at the end; headless, only with an explicit `--profile`, they are written after each request.
  Sections a version does not know are kept. A file that cannot be read is copied to `profile.json.bad` (then
  `.bad-2` and so on) before it is replaced; what can still be used of it is used, and the status line says so. A
  file of a newer version is left alone, and nothing is saved in that session. Several programs can use one file:
  each writes only what changed in it into the file as it is then (`merge.rs`), under a short lock on
  `profile.json.lock`. Where two changed the same thing the later one counts, and a running program does not pick
  up what another changed until its next start. Options that a version does not know stay. The size of the window is kept, its position is not, because the
  display may be gone.
- **Preferences** are the options of the command `preferences.set`, so scripts, MCP and the window use the same
  checks and store. They apply at once and are not undo steps. Grid and export options stay with their own
  commands; the window shows them too, through `options.set`.
- **The interface scale** ends where less than 640 x 400 points would be left, so no value locks anybody out.
  Ctrl+0 is the normal size.
- **The key map** saves what differs from the Classic Modeling keys, so keys that later versions add arrive, also
  beside a list from version 0.1.0. A
  binding is a key and how it is used: `W` (press), `Tap Space` (let go before it counts as held) or `Hold X`
  (only while it is down). Taps and holds may share a key. Only tools, snapping and the hotbox can be held.
- **A key that is taken** changes hands only after a question, or with `replace` in a script; Escape keeps it.
  Escape, Enter and Tab have a fixed meaning, and Ctrl, Shift, Alt, Super and the lock keys cannot be used alone. A
  key file is imported without the entries that cannot run here, and the status line names them.
- **Option boxes open for every command.** The box says why it cannot run, and Create and Apply wake up when it can.
  On shelf and toolbox buttons a double click or the context menu opens it. The first click of a double click on a
  working button has already run it; that edit is undone when the box opens.
- **Recovery copies** are in `recovery` beside the profile, one set of files per running program with a lock, so
  two programs do not take each other's work. Saving, or a proper end, removes them. Recovered work counts as
  unsaved, and saving it over a file that changed since asks first. The copy stays until then.
  A copy is due after `autosave_minutes`, at once after an edit that made more than 128 MB of geometry, and soon when
  memory is short. A large scene is copied less often. Only the digests in the copy are checked, so writing it does
  not take much memory.
- **The window belongs to a second process** (`mesh-app/src/watch.rs`). The first one only waits for it. Without memory
  or stack, or after an error in a graphics driver, a program ends on the spot and can tell nobody; the first process
  then writes the reason to `i7mesh-error.log` (`%TEMP%` on Windows, else beside the profile), starts the program again
  with a message, and the recovery copy is offered. A program that fails within 20 seconds is not started again; on
  Windows a message box says so. A panic and a lost graphics device are noticed by the program itself, which writes one
  last copy first. After the second loss it draws in software. On Unix the second process saves a copy and ends when
  the first one is gone. `--headless` has no second process. `I7MESH_TEST_FAIL=panic:30` (also `abort`, `memory`,
  `stack`, `graphics`) fails on purpose after 30 seconds.
- **Memory is asked for before it is used.** Rust ends a program that gets none, without a panic. `budget.rs` in
  mesh-scene estimates what a command will need (about 1500 bytes for a face) and refuses it with the numbers when that
  is more than the system can give now (`mesh_core::memory`), less a reserve and what saving the scene takes. There is
  no fixed limit on the size of a scene apart from the 500 million faces of one smoothing, where 32-bit numbers end.
  The estimate can be wrong and other programs can take the memory in between, so this makes such an end rare, not
  impossible. The oldest undo steps go when they hold more than a quarter of the memory, or when it runs short; a note
  says so.
- **Copies share their mesh** until one of them is edited: in memory, in the file, after loading, and on the graphics
  device. An edit of several copies with the same components is computed once and they go on sharing.
- **What is drawn follows the screen, not the mesh** (`mesh-view/src/upload.rs`). Copies in one place are drawn once. Of
  dense wires and points only as many are drawn as it takes to cover the object, as a tint through which its shape
  shows. A surface with triangles smaller than a pixel is drawn from a coarser level, made by joining the vertices in
  one cell of a grid. When a pane still has more triangles than the device draws in good time, the cells grow up to 8
  pixels; from 3 on the pane says so. Drawing goes to the device in pieces, because Windows takes the device away from
  a program when one piece runs for two seconds.
- **Buffers for a scene are made by `upload` in mesh-view and nothing else.** wgpu ends the program when a buffer is too
  large or there is no room and nobody asks. What does not fit is shown as a box, and the pane says so. The limit
  for one buffer is that of the device, not the 256 MB that wgpu starts from.
- **MCP tools refuse to drop unsaved work** of the private copy without `discard: true`. Leaving an attached
  program never ends it. The copy in use ends only when the one from `launch` or `attach` answers; when that
  fails, the tool error has the reason and nothing has changed. `close_app` goes back to the settings the server
  was started with.
- **Both programs come from `mesh-app`**, so that they are always built side by side and Cargo gives the tests
  both.
- **Option boxes open in the corner of the panes that hides least** of the active pane, where the preview is, and
  of other windows, or above or below one of those windows.
- **A drag is told in the status line** with its total so far, in the display unit.
- **Wires of dense meshes are drawn fainter** the closer their edges are on screen, so that a small selected
  object still shows its shape.
- **An inset stays on the surface.** Where its outline crosses one crease, the vertex slides along that crease, so
  every face keeps its plane; the border is a little uneven there when the crease meets the outline at two
  different angles. Where more than two slopes meet no single vertex can do that: it goes to the best place on
  the surface, and a note says so. Extrude with an offset works the same way.
- **Bevel width** is measured at right angles to the edge within each neighbouring face. Rounded bevels stay
  smooth; other new creases over 30 degrees become hard edges.
- **The bevel of an outline in a flat face** keeps its width where a seam of that face ends at it, such as the seams
  around a drilled hole: the corner goes where the two offset lines meet and not along the seam.
- **Booleans** work on closed meshes. The first selected is the target: it keeps its name, place, pivot and hierarchy,
  and the others are applied to it one after the other. Menu, shelf and option box name the target, and
  while the pointer is on one of them or the box is open, the panes emphasize and label it in place of the object
  selected last. With Keep the others are only read: they may be locked, and their saved sets stay with them. The
  solid kernel is described [below](#the-solid-kernel).
- **Booleans run on a thread of their own**, one at a time, and the document stays with the interface. A result is
  used only if the command would still ask for the same: the same meshes, by identity, in the same places relative to
  each other. There are no counters that could be forgotten, moving a group that holds everything or renaming a mesh is
  fine, and whatever else happens drops the result with a message that names the mesh. One pending command at a time;
  a second one is refused. It becomes one undo step when it is done, after whatever was done meanwhile, and leaves a new
  selection alone. Undo before that takes back the pending command itself. While something is dragged the result waits,
  since the drag ends on the state it began with. The first 12 ms are waited for, so small parts change in the same
  frame. An option box shows the scene as it is until its preview is there; OK can be pressed before.
- **Live booleans** (`live` on union, difference and intersection) keep the target, its mesh before the cuts and the
  cutters. The mesh that is shown is a cache. Whether it is up to date is found by asking for the inputs again and
  comparing them with those it was made of, so nobody has to report a change, and moving everything together computes
  nothing. A result is put into every state that asks for just this one, the history too; it is not an undo step and does
  not make the scene unsaved. While something is dragged, a job runs to its end although the hand has gone on, then the next one
  starts from where it is now, and several targets take turns. So a slow result comes late, but it comes. The
  exception is a target whose cutter is itself cut live: it waits for the exact result of that one, which comes when
  the hand rests or lets go. A late result is only
  shown (`Engine::state`), until the exact one is there. What is committed, saved and undone never has it, so nothing
  depends on how fast the hand or the machine was. When a drag ends, the job is dropped if it is for another place. Beside an open
  option box both are computed, what the preview shows and then what the scene itself needs, since other commands work on that. Results out of date are shown, but are never exported, copied or edited.
- **Editing the result of a live boolean bakes it**, in the same undo step and with a warning. The ids of new faces are
  given out anew with every result, so there is nothing an edit could hold on to; for the same reason saved sets
  keep only components that the mesh before the cuts has too. There is no graph of operations. Inputs of the
  target, such as its width, change the mesh before the cuts, and it stays live. Cutters without further use are hidden,
  not deleted.
- **A copy of a cutter cuts too**; a copy of the target alone is an ordinary mesh, and one together with all its cutters is
  a live boolean of its own. Hidden cutters go on cutting. A locked target refuses whatever would cut it anew.
- **Cutters are drawn see-through**, after everything solid and the far ones first, with faint lines, because glass alone is
  hard to make out on a grey part. They are pushed back a little in depth, as their surface lies in the walls they
  cut. While components are edited they are not in the way of the pointer, unless they are edited themselves or nothing else is there.
- **A target and its cutter selected together mean only what is between them**, for Change Kind, Swap and Remove. A cutter
  alone means everything it cuts, a target alone all its cutters.
- **Rims** of holes, bosses and caps have a command of their own, `select.rim`, because three or five edges meet in
  their corners and a loop ends there. It follows hard edges as long as they do not fork, else the outline of the flat
  surface beside the edge: the one with the hole in it, or the one that turns least. Where both sides are alike, as on a
  plain box, it asks for faces. A double click still takes the loop only, and says so when there is a rim.
- **Edge loops** go on only through vertices with four edges and faces all around; a border edge takes its whole
  border. The rim of a cylinder whose cap is one polygon has three edges in every vertex, so it is not a loop:
  select the cap and use Perimeter Edges. A cap with another ring in it makes the rim a loop.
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
- **Exports** are +Y up unless `up` is `z`, which turns the part for programs that expect +Z up.
- **Grid lines and origin axis lines** are separate switches of each pane (`view.toggle` with `grid` or `axis_lines`).
  Without the axis lines an ordinary grid line runs through the origin. The switches of the whole program (Display >
  Grid, and Axes in its options) hide them everywhere; a pane that then turns them on says why nothing shows. A
  profile from before the second switch gives it the value of the first.
- **Checksums are not signatures.** They come from the same release as the package, so they protect against damaged
  downloads, not against someone who can publish releases.
- **Reversed depth** with an infinite far plane; the scene can lie far from the origin.

## The solid kernel

Booleans use [manifold-rust](https://crates.io/crates/manifold-rust) 0.19 (Apache-2.0), a port of the Manifold
library to safe Rust. Candidates were built and run in December 2026 over 19 families of pairs with all three
operations: apart, touching, flush, enclosed, equal, turned, several parts, self-crossing, inside out. Every result
had to be closed and to have the analytic volume.

| Crate | License | Wrong results | |
|---|---|---|---|
| manifold-rust 0.19.10 | Apache-2.0 | 3 | all with an inside-out operand, which is turned before the kernel sees it |
| boolmesh 0.2.3, golf_boolmesh 0.3.0 | MPL-2.0 | 6 each | also fail on meshes that cross themselves; an empty result is an error |
| csgrs 0.20.1 | MIT | 34 | leaves open edges at T-junctions, slow; depends on a withdrawn crate |
| manifold3d, manifold-csg | Apache-2.0 | not run | C++, fetched and built with cmake; hard to build for Windows from Linux |

Two more reasons: it says for every triangle which face it comes from, and it has a second engine with exact
numbers for input that rounding would spoil. Everything about it is in `mesh-ops/src/boolean/kernel.rs`. A kernel that
takes and returns triangles with a tag can replace it there.

What is done around it:

- **Before.** Open meshes and those with faces that disagree about the outside are refused by name, with the number of
  edges. A mesh that is inside out is turned first of all, with a warning. Planes of both meshes that only rounding keeps apart
  (1e-8 of the size) are made equal.
- **Check.** Every triangle of the result has to lie in the plane of the face it is said to come from. If not, the exact
  engine tries, and if that fails too the command is refused. Of 16000 random pairs, most with planes in common, this
  happened with one.
- **Common surface.** Where both have the same surface, it is the target's, with its faces and edges. The fast engine
  settles such a tie by moving one mesh by next to nothing along the axes, so it is tried once and once mirrored; only
  when edges of the target are missing both times does the exact engine run, which keeps them all but takes ten times
  as long or more. With over 20000 triangles in both meshes the exact one is not asked for that: the result has the
  right shape, faces of the other mesh replace some of the target's in the common surface, and a warning says so.
- **Faces.** Triangles of one source face become polygons again. Faces have no inner loops, so one with holes is cut
  into simple polygons by short seams, two per hole at most. Faces that end up in one plane stay separate. If polygons
  do not close or change the volume, the triangles are kept as they are.
- **Ids.** What is left of the target keeps its ids. Of a face that was cut the largest piece keeps the id, and a
  shortened edge is a new one. All else, everything of the other mesh included, gets new ids in the order of the faces it
  lies on, the target's first. The same input gives the same ids. Saved sets follow both meshes.
- **Attributes.** Every face lies in one source face and takes its material and UVs. Hard edges stay hard; new edges
  are hard where the surface turns by more than 30 degrees.
- **Time.** It runs on its own thread, shows its stages in the status line and has no limit; Escape, the button there or Edit >
  Cancel Work stops it. The kernel looks for that between its steps, the rest every 1024 rounds. One step of
  the kernel, such as reading a mesh in, cannot be stopped; nobody waits for it, only the next boolean does. When there is a
  usable result already, the exact engine gets 60 seconds to improve it.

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
| `edit.cancel_work` | document |  | works |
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
| `file.discard_recovered` | shell | id* | works |
| `file.export_3mf` | shell |  | planned |
| `file.export_glb` | shell |  | planned |
| `file.export_obj` | shell | path, overwrite, unit, up, selected_only | works |
| `file.export_stl` | shell | path, overwrite, unit, up, selected_only, ascii | works |
| `file.import_obj` | shell | path, unit | works |
| `file.import_stl` | shell |  | planned |
| `file.new` | shell | discard | works |
| `file.open` | shell | path, discard | works |
| `file.quit` | shell | discard | works |
| `file.recover` | shell | id, discard | works |
| `file.save` | shell | overwrite | works |
| `file.save_as` | shell | path, overwrite | works |
| `help.cancel_update` | shell |  | works |
| `help.check_updates` | shell |  | works |
| `help.documentation` | shell |  | works |
| `help.install_update` | shell |  | works |
| `help.report_issue` | shell |  | works |
| `help.restart` | shell | discard | works |
| `keys.bind` | shell | keys*, command*, params, instead_of, replace | works |
| `keys.export` | shell | path, overwrite | works |
| `keys.import` | shell | path | works |
| `keys.list` | shell |  | works |
| `keys.reset` | shell | command, params, replace | works |
| `keys.unbind` | shell | keys* | works |
| `layout.four` | shell |  | works |
| `layout.single` | shell |  | works |
| `layout.toggle_maximize` | shell | pane | works |
| `layout.two_side` | shell |  | works |
| `layout.two_stacked` | shell |  | works |
| `measure.selection` | document |  | works |
| `mesh.boolean_bake` | document | cutters | works |
| `mesh.boolean_difference` | document | keep, live | works |
| `mesh.boolean_intersection` | document | keep, live | works |
| `mesh.boolean_kind` | document | kind | works |
| `mesh.boolean_release` | document |  | works |
| `mesh.boolean_swap` | document |  | works |
| `mesh.boolean_union` | document | keep, live | works |
| `mesh.boolean_update` | document |  | works |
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
| `options.reset` | shell | command* | works |
| `options.set` | shell | command*, params* | works |
| `outliner.expand` | shell | open* | works |
| `outliner.rename` | shell |  | works |
| `panel.toggle` | shell | panel* | works |
| `preferences.get` | shell |  | works |
| `preferences.reset` | shell | page | works |
| `preferences.set` | shell | ui_scale, theme, accent, tooltip_delay, double_click_time, hotbox_delay, marking_delay, scrub_speed, background_color, grid_color, wire_color, selection_color, hover_color, navigation, orbit_drag, pan_drag, zoom_drag, orbit_speed, zoom_speed, wheel_reversed, zoom_to_pointer, handle_size, handle_reach, snap_follows_grid, snap_step, rotate_step, scale_step, snap_reach, pick_reach, marquee_encloses, hover_highlight, double_click_extends, new_scene_unit, autosave_minutes, open_last, check_updates, recent_limit | works |
| `project.browse` | shell |  | planned |
| `project.connect` | shell |  | planned |
| `project.promote` | shell |  | planned |
| `project.save_to_server` | shell |  | planned |
| `select.all` | document |  | works |
| `select.back` | document |  | works |
| `select.boolean_partner` | document |  | works |
| `select.border` | document |  | works |
| `select.clear` | document |  | works |
| `select.convert` | document | to, contained | works |
| `select.cut_faces` | document |  | works |
| `select.delete_set` | document | name* | works |
| `select.edge_loop` | document |  | works |
| `select.edge_ring` | document |  | works |
| `select.face_loop` | document |  | works |
| `select.forward` | document |  | works |
| `select.grow` | document |  | works |
| `select.grow_loop` | document |  | works |
| `select.hierarchy` | document |  | works |
| `select.instances` | document |  | works |
| `select.invert` | document |  | works |
| `select.load_set` | document | name*, op | works |
| `select.loop_between` | document |  | works |
| `select.mode` | document | mode* | works |
| `select.perimeter` | document |  | works |
| `select.rim` | document |  | works |
| `select.save_set` | document | name* | works |
| `select.set` | document | items*, op | works |
| `select.shell` | document |  | works |
| `select.shortest_path` | document | by_length | works |
| `select.shrink` | document |  | works |
| `select.shrink_loop` | document |  | works |
| `select.similar` | document | by, angle, tolerance | works |
| `select.toggle_mode` | document |  | works |
| `select.uv_mode` | shell |  | planned |
| `select.vertex_loop` | document |  | works |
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
| `window.preferences` | shell | page | works |
| `window.shortcuts` | shell | search | works |
| `window.tear_off` | shell | menu* | works |
| `window.ui_scale` | shell | step* | works |
