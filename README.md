# i7mesh

**A 3D polygon modeling tool, in active development.**

> **Status: early development (0.1.0).** This is a foundation, not a finished modeler. Expect missing
> features, rough edges and changes that break things, possibly including the file format. Keep copies of
> anything you care about. [docs/STATUS.md](docs/STATUS.md) lists what works and what does not.

A polygon modeler for the desktop: four panes, menus that tear off, option boxes with live previews, a
shelf, an outliner and a channel box, and the key layout of the classic polygon workflow. It is written
in Rust on egui and wgpu. Everything it does is a command, so menus, keys, tests and agents all work
the same way.

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): how it is built, the control protocol, all commands
- [docs/FORMAT.md](docs/FORMAT.md): the `.i7mesh` file
- [docs/STATUS.md](docs/STATUS.md): what works, what is missing, what comes next

![Dragging extruded faces up with the move handle](docs/screenshots/1-move-extruded-faces.png)

What does not work yet is visible but disabled, and says why when you point at it.

## Run

Needs Rust (`rust-toolchain.toml` selects the version) and, on Linux, a Vulkan driver. All commands run in the
repository root.

```sh
cargo run --bin i7mesh                   # a window
cargo run --bin i7mesh -- part.i7mesh    # with a file
```

Settings (preferences, options, keys, shelves, recent files, window size) are kept in
`~/.config/i7mesh/profile.json`, or with `--profile PATH` elsewhere; `--profile none` keeps nothing. Copies of
unsaved work go to the folder `recovery` beside it; after a crash the next start offers them.
`i7mesh --help` lists all options.

First steps:

| Do this | How |
|---|---|
| Create | Create menu; the small square beside an item opens its options |
| Orbit, pan, zoom | Alt + left, middle, right drag; the wheel zooms |
| Maximize a pane and back | tap Space over it |
| Select, move, rotate, scale | Q, W, E, R |
| Objects, vertices, edges, faces | F8, F9, F10, F11 |
| Whole edge loops, whole shells | double click |
| Part of a loop, ring or row of faces | click one end, Shift + double click the other; a direct neighbor gives all of it |
| Rim of a hole or a cap | pick one edge of it, Select > Rim |
| Drill, join, intersect | select the target, Shift + click the others, Mesh > Boolean |
| Frame the selection, everything | F, A over a pane |
| Extrude, bevel | Ctrl+E, Ctrl+B |
| Undo, redo | Ctrl+Z, Ctrl+Shift+Z |
| Keep a menu open | the dashed line at its top |
| See and change the keys | Window > Hotkey Editor |
| Colors, size, mouse, snapping, units | Window > Preferences |
| Options of a shelf or tool button | double click or right click, also while it is disabled |

Numbers take units, fractions and sums, and changes of the old value: `25 mm`, `1/8 in`, `1 ft 6 in`,
`50 mm - 1/8 in`, `+=5 mm`, `*=2`.

### Windows 10

`scripts/package-windows.sh` cross-compiles a zip with `i7mesh.exe` from Linux. It needs mingw-w64, `zip` and Python,
and puts the licenses of the libraries into the zip.
If the program does not start, see `%TEMP%\i7mesh-error.log`.

## Feedback

Open an issue, one per problem or request: what you did, what you expected and what happened. A screenshot helps.

## Use it from Claude Code

`i7mesh-mcp` is an MCP server that lets an agent run commands, click, type and look at screenshots. It
starts its own i7mesh without a window, so it never gets in the way of your desktop.

```sh
cargo build
claude mcp add i7mesh -- "$PWD/target/debug/i7mesh-mcp"
```

For everyone who works on a repository, put the same into its `.mcp.json`:

```json
{ "mcpServers": { "i7mesh": { "command": "/path/to/i7mesh/target/debug/i7mesh-mcp", "args": ["--size", "1600x1000"] } } }
```

Options after the program go to the i7mesh it starts. To let an agent work in *your* window instead,
start the window with a control socket and have the agent `attach` to it, or register the server with
`--connect`:

```sh
cargo run --bin i7mesh -- --control unix:$XDG_RUNTIME_DIR/i7mesh.sock
claude mcp add i7mesh-window -- "$PWD/target/debug/i7mesh-mcp" --connect "$XDG_RUNTIME_DIR/i7mesh.sock"
```

Whoever can use the server or the socket can read and write files as you. The socket is open to your
user only, and there is no network port.

| Tools | |
|---|---|
| `launch` `attach` `get_status` `close_app` | which i7mesh to work with; optional, the first other call starts one |
| `new_scene` `open_scene` `save_scene` | files; unsaved work is only dropped with `discard` |
| `run_command` `list_commands` `session` | everything the menus do, by name |
| `get_scene` `get_mesh` `get_selection` `get_history` `get_ui` | state |
| `find_widgets` `click_widget` `set_field` `locate` | controls by name |
| `pointer` `scroll` `key` `type_text` `step` `resize` | plain input; `pointer` also drags |
| `screenshot` | the window or one part of it, as an image |

## Drive it from a script

Without a window, one JSON request per line on standard input:

```sh
cargo run --bin i7mesh -- --headless <<'END'
{"id": 1, "method": "command.run", "params": {"command": "create.box", "params": {"width": "40 mm"}}}
{"id": 2, "method": "ui.pointer", "params": {"action": "click", "at": {"widget": "menu.create"}}}
{"id": 3, "method": "screenshot", "params": {"path": "/tmp/i7mesh.png"}}
END
```

The methods are listed in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#control-protocol). In Rust,
`mesh_control::Client` does the talking.

## Test

```sh
cargo test --workspace
```

Nothing opens a window or needs a display. Pictures are drawn by the software renderer (Mesa llvmpipe),
so they do not depend on the graphics card. The end-to-end tests are in `crates/mesh-app/tests`:
`basics.rs` does each basic task once with pointer and keyboard, `tasks.rs` does whole pieces of work the
same way, `sweep.rs` tries every command, menu item, key and shelf button, and the others go through one
area each.
