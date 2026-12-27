# Status

State of 27 December 2026, version 0.1. The first goals are the shell, selection and direct modeling.
How things work is in
[ARCHITECTURE.md](ARCHITECTURE.md), with the table of all commands.

## In short

The foundation stands: a desktop program with four panes, menus, shelf, outliner and channel box, in which
polygon parts can be made, edited, measured, saved, reopened and exported as OBJ or STL. Every action is a
command, and an MCP server drives the same interface without a window. 197 of 212 commands work. The other 15
are visible, disabled and say why.

Union, difference and intersection work on closed meshes, so round holes in a plate are one command. With `live` the
cutters stay, see-through, and the result follows them, also after saving and opening. Outliner and channel box show what
cuts what and whether the result is up to date. The project server, UVs, Lua and evaluated construction history do not exist yet.

![The bracket of the smoke session](screenshots/4-assembly-maximized-pane.png)

More pictures: [moving faces](screenshots/1-move-extruded-faces.png),
[options with a preview](screenshots/2-bevel-options-with-preview.png),
[marking menu and torn-off menu](screenshots/3-marking-menu-and-palette.png),
[a live boolean](screenshots/5-live-boolean.png). All were made over MCP.

## Checked

On Linux with the software renderer. The Wine and Linux package rows are from before background and live booleans and have
not been repeated since:

| | |
|---|---|
| `cargo build` | no warnings |
| `cargo test --workspace` | 703 passed, 0 failed, 3 ignored |
| `cargo clippy --workspace --all-targets` | no warnings |
| `cargo fmt --all --check` | clean |
| `scripts/package-windows.sh` | builds; under Wine the program drilled a box and ran a newly bound key |
| `cargo test --workspace` built for Windows (gnu), under Wine | passed |
| The Windows package on Windows 10 22H2 in a virtual machine, without a graphics card | live hole cut, changed, undone, saved, opened, baked over MCP; in the window a boolean of 90000 faces ran in the background and followed its cutter |
| `scripts/package.py` on Linux | builds; the package replaced programs that were running |

The ignored ones are a speed measurement to run by hand, a code sample in a comment, and the test of finished
packages, which the release workflow runs. 219 of the tests
drive the whole program with pointer, keys and commands (`crates/mesh-app/tests`).

A smoke session over MCP built the bracket above by hand: box, picked and extruded faces, a dragged handle, two
through holes, a rounded edge from the option box, linked screws in a group; the result was a closed mesh
without findings, saved, exported and identical after reopening. A second one bound a key to Difference in the
Hotkey Editor, drilled four holes into a plate with it, picked a rim, beveled it, restarted the program with its
settings and used the key again. The real window was run on a private virtual display with mouse and key events:
recording a key combination, double clicks at normal speed, closing. There, and under Wine, a program stamped 0.1.40
found 0.1.41 on a server on the same computer, installed it, asked about unsaved work and came back as 0.1.41 with the
same file. In a window on such a display a live hole followed its dragged pin, Ctrl+Z took that back, and Escape stopped
a boolean of two dense spheres.

Not checked: a physical graphics card and monitor in daily use, high-DPI and several monitors, Wayland, macOS,
Windows on a real computer (also how virus scanners treat an update), and exported files in a slicer.

## Works

| Area | |
|---|---|
| Workspace | One, two or four panes with draggable dividers; tap Space to maximize and restore; menus and shading per pane; settings and layout survive a restart |
| Cameras | Orbit, pan, zoom at the pointer, frame, camera history, locked orthographic views |
| Grid | Fixed extent, major and minor lines, axes, labels, options; grid lines and origin axis lines switch separately in each pane; snapping follows it or has its own step |
| Commands | Menus with option squares and tear-off grips, option boxes with live preview (they open for every command, and say why it cannot run now), shelves with pinned settings, hotbox, marking menus, context lists, toolbox |
| Keys | Hotkey Editor for every command: search, find by pressing, several keys each, press, tap or hold, conflict check, reset, files to pass on |
| Preferences | Interface size, three themes, colors, grid, mouse and wheel, handles, snapping, selection, units, start, export; they apply at once |
| Help | Updates from the releases on GitHub with a check at the start that can be turned off, version, keys, documentation, reporting an issue |
| Recovery | Copies of unsaved work every minute, offered after a crash; the program starts again by itself and says why |
| Large scenes | Edits that would not fit in memory are refused with the numbers; copies share their mesh; dense objects are drawn as finely as the screen shows |
| Selection | Object, vertex, edge, face; click, marquee, loop, ring, rows of faces and vertices, the part between two of them, shell, path, border, rim of a hole, perimeter, similar, grow, shrink (also along a loop), convert; saved sets; its own back and forward history |
| Transforms | Move, rotate and scale handles; snapping to grid, edge, vertex and steps; pivot editing; channel box with units, sums, relative values and scrubbing |
| Create | Box, plane, sphere, icosphere, cylinder, cone, torus, pipe, disc, datum; the inputs stay editable until the mesh is edited |
| Edit mesh | Extrude, inset, bevel, bridge, fill, insert loop, split, connect, slide, poke, detach, extract, merge, collapse, dissolve, harden, soften |
| Mesh | Union, difference, intersection (closed meshes; the first selected is the target), combine, separate, mirror, smooth, triangulate, quadrangulate, reverse, fill holes, clean up, check |
| Live booleans | Cutters stay and the result follows them; change the kind, swap, remove, update, bake; marks in the outliner, a section in the channel box; select the cut faces, the cutters or the target; computed in the background, can be cancelled |
| Scene | Groups, parenting, linked copies, duplicate special, hide, lock, freeze, reset, bake in place, align, match, 200 undo steps |
| Files | `.i7mesh` with checks on reading and writing, OBJ in and out, STL out, view as PNG; both fixtures open |
| Automation | Control protocol on standard streams or a private socket; MCP server with 26 tools and screenshots |

## Disabled, with a reason in the interface

| Command | Reason shown |
|---|---|
| `file.import_stl`, `file.export_3mf`, `file.export_glb` | not implemented yet |
| `tool.multi_cut` | not implemented yet; `edit_mesh.cut` makes one cut along a given path for scripts |
| `tool.soft_select` | not implemented yet |
| `view.isolate` | not implemented yet; hide the rest instead |
| `select.uv_mode`, `uv.project`, `uv.unfold`, `uv.pack`, `uv.editor` | UV editing is not implemented yet |
| `project.connect`, `project.browse`, `project.save_to_server`, `project.promote` | The project server is not part of this version |
| Textured shading (key 6), a value of `view.shading` | Textured display is not implemented yet |

## Planned, but nowhere in the interface

Nothing pretends to do these; they have no menu entry.

- **Windows of their own.** Torn-off menus and option boxes float inside the main window. They cannot go to a
  second monitor.
- **Panes** hold model views only: no UV editor, section view, issue list, asset browser or second outliner. The
  named Layout, Inspect and UV workspaces are missing.
- **Grid**: no adaptive extent and no working plane from a face or datum.
- **Handles** move and rotate along the world axes and scale along the object's. Local, parent, view and normal
  orientation, the free trackball and the small menu on a held W, E or R are missing. `transform.move` takes a
  `space` in scripts.
- **Keys**: Ctrl+Tab (mixed mask), Ctrl+A (attribute inspector), Shift+G (repeat at the pointer) and
  B + drag (falloff) do nothing.
- **Selection**: no lasso, no paint, no list of overlapping objects, no live queries.
- **Creating** by dragging in a pane, curves, profiles, sweep, revolve, thicken, bend, reduce, remesh and quad draw.
- **Insert loop and slide** work through their options with a preview, not as tools dragged in the pane.
- **Construction history** is not a graph. The inputs of a primitive and the cutters of a live boolean are the only
  things that can be edited later. Any other edit of the result bakes the boolean.
- **Shelves** cannot be exported as files. **Layers** and materials are missing.
- **Hotkey profiles** other than Classic Modeling do not come with the program; keys can be exported and imported.
- **Edits other than booleans run in the interface thread.** On a mesh of 100000 faces the operations measured took 28 to
  100 ms and smoothing 0.5 s (release build), and the window waits meanwhile. A union of two such meshes takes 2 to 3 s, 5 s
  when they lie in the same place, and a hole through one 1.5 s; the window goes on, and it can be cancelled. The frame that
  first shows the result still takes long: 0.2 s for 100000 faces, for the drawing and picking data, which
  are made in the interface thread. Frame rates have not been measured on a real desktop.
- **A live boolean is computed from the start every time.** All its cutters are applied one after the other, also when only
  one was moved. With 10 holes of 16 sides in a plate that takes 0.2 s, with 30 of them 0.6 s and with 60 of them 2 s
  (release build). A one-shot boolean takes as long. Where a cutter is itself cut live, the outer target does not follow
  a drag until the hand rests or lets go.
- **Lua**, the catalog, publishing and rsnav have not been started.

## Design decisions

The full list with reasons is under [Decisions](ARCHITECTURE.md#decisions). Those that a user notices first, and
that are easy to change:

- An option box follows the selection instead of freezing its target.
- A tap of Space, framing and shading keys act on the pane under the pointer.
- Selecting is not an undo step; it has its own history.
- Deleting an edge or vertex removes its faces, Ctrl+Delete dissolves.
- Editing a linked copy edits all of them; Make Unique separates one.
- Primitives start at 20 mm on a 120 mm grid. +Y is up, also in exports unless Preferences say Z.
- Extra mesh data (hard edges, UVs) is in an additional record that readers of the original format ignore.
- The control socket is private to the user, and there is no network port.

## Next steps

In this order, since each makes the next more useful:

1. **Use it for a day** on the real desktop and note what the hands miss. Handle orientation, tools dragged in the
   pane (insert loop, slide, Multi-Cut) and soft selection are the likely ones.
2. **3MF export**, with a check in a slicer.
3. **Separate windows** for palettes and panes, with the recovery of windows from a lost monitor.
4. **Other edits, and the data for drawing, on a worker thread**, with frame times measured on the reference desktop.
5. **A construction graph** with stable names for its results.
6. UVs, materials and GLB; then the catalog, the server and Lua.
