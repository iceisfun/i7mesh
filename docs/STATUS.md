# Status

State of 25 December 2026, version 0.1.0. The first goals are the shell, selection and direct modeling.
How things work is in
[ARCHITECTURE.md](ARCHITECTURE.md), with the table of all commands.

## In short

The foundation stands: a desktop program with four panes, menus, shelf, outliner and channel box, in which
polygon parts can be made, edited, measured, saved, reopened and exported as OBJ or STL. Every action is a
command, and an MCP server drives the same interface without a window. 164 of 182 commands work. The other 18
are visible, disabled and say why.

There are no Booleans yet. A hole is made by inset, delete and bridge, so round holes in a plate take work by
hand. The project server, UVs, Lua and evaluated construction history do not exist yet.

![The bracket of the smoke session](screenshots/4-assembly-maximized-pane.png)

More pictures: [moving faces](screenshots/1-move-extruded-faces.png),
[options with a preview](screenshots/2-bevel-options-with-preview.png),
[marking menu and torn-off menu](screenshots/3-marking-menu-and-palette.png). All were made over MCP.

## Checked

From an empty target directory (`cargo clean`), on Linux with the software renderer:

| | |
|---|---|
| `cargo build` | no warnings |
| `cargo test --workspace` | 455 passed, 0 failed, 2 ignored |
| `cargo clippy --workspace --all-targets` | no warnings |
| `cargo fmt --all --check` | clean |

The two ignored ones are a speed measurement to run by hand and a code sample in a comment. 130 of the tests
drive the whole program with pointer, keys and commands (`crates/mesh-app/tests`).

A smoke session over MCP built the bracket above by hand: box, picked and extruded faces, a dragged handle, two
through holes, a rounded edge from the option box, linked screws in a group; the result was a closed mesh
without findings, saved, exported and identical after reopening. The real window was started on a private
virtual display, driven through its control socket and closed.

Not checked: a physical graphics card and monitor in daily use, high-DPI and several monitors, Wayland, macOS,
Windows, and exported files in a slicer.

## Works

| Area | |
|---|---|
| Workspace | One, two or four panes with draggable dividers; tap Space to maximize and restore; menus and shading per pane; settings and layout survive a restart |
| Cameras | Orbit, pan, zoom at the pointer, frame, camera history, locked orthographic views |
| Grid | Fixed extent, major and minor lines, axes, labels, options; snapping follows it or has its own step |
| Commands | Menus with option squares and tear-off grips, option boxes with live preview, shelves with pinned settings, hotbox, marking menus, context lists, toolbox, changeable keys with conflict check |
| Selection | Object, vertex, edge, face; click, marquee, loop, ring, shell, path, border, perimeter, similar, grow, shrink, convert; saved sets; its own back and forward history |
| Transforms | Move, rotate and scale handles; snapping to grid, edge, vertex and steps; pivot editing; channel box with units, sums, relative values and scrubbing |
| Create | Box, plane, sphere, icosphere, cylinder, cone, torus, pipe, disc, datum; the inputs stay editable until the mesh is edited |
| Edit mesh | Extrude, inset, bevel, bridge, fill, insert loop, split, connect, slide, poke, detach, extract, merge, collapse, dissolve, harden, soften |
| Mesh | Combine, separate, mirror, smooth, triangulate, quadrangulate, reverse, fill holes, clean up, check |
| Scene | Groups, parenting, linked copies, duplicate special, hide, lock, freeze, reset, bake in place, align, match, 200 undo steps |
| Files | `.i7mesh` with checks on reading and writing, OBJ in and out, STL out, view as PNG; both fixtures open |
| Automation | Control protocol on standard streams or a private socket; MCP server with 26 tools and screenshots |

## Disabled, with a reason in the interface

| Command | Reason shown |
|---|---|
| `mesh.boolean_union`, `_difference`, `_intersection` | Booleans need a solid kernel, which has not been chosen yet |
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
- **Construction history** is not a graph. The inputs of a primitive are the only thing that can be edited later.
- **Shelves** cannot be exported as files. **Layers** and materials are missing.
- **Recovery** after a crash: saving is safe, but there is no autosave.
- **Edits run in the interface thread.** On a mesh of 100000 faces the operations measured took 28 to 100 ms and
  smoothing 0.5 s (release build), during which the window waits. Frame rates have not
  been measured.
- **Lua**, the catalog, publishing and rsnav have not been started.

## Design decisions

The full list with reasons is under [Decisions](ARCHITECTURE.md#decisions). Those that a user notices first, and
that are easy to change:

- An option box follows the selection instead of freezing its target.
- A tap of Space, framing and shading keys act on the pane under the pointer.
- Selecting is not an undo step; it has its own history.
- Deleting an edge or vertex removes its faces, Ctrl+Delete dissolves.
- Editing a linked copy edits all of them; Make Unique separates one.
- Primitives start at 20 mm on a 120 mm grid. +Y is up, also in exports.
- Extra mesh data (hard edges, UVs) is in an additional record that readers of the original format ignore.
- The control socket is private to the user, and there is no network port.

## Next steps

In this order, since each makes the next more useful:

1. **Use it for a day** on the real desktop and note what the hands miss. Handle orientation, tools dragged in the
   pane (insert loop, slide, Multi-Cut) and soft selection are the likely ones.
2. **Booleans.** Compare solid kernels on the plate and cylinder fixtures then make
   `mesh.boolean_*` ready. This opens printed parts with round holes.
3. **3MF export**, with a check in a slicer, and an option for +Z up.
4. **Separate windows** for palettes and panes, with the recovery of windows from a lost monitor.
5. **Edits on a worker thread**, with frame times measured on the reference desktop.
6. **Autosave**, then a construction graph with stable names for its results.
7. UVs, materials and GLB; then the catalog, the server and Lua.
