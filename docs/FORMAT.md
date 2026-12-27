# Portable i7mesh snapshot | Experimental profile 0.1

This describes the records present in the attached examples, and under "What i7mesh adds" the fields and records the application writes beyond them. Other application features and record kinds are not specified yet. The two fixtures intentionally use an already evaluated polygon mesh.

The implementation is `crates/mesh-store`: `container.rs` (SQLite, digests, references), `snapshot.rs` and `scene_record.rs` (JSON records), `polygon.rs` (binary records).

## Container identity

- A portable file is a single closed SQLite database. SQLite application_id is 0x49374D48 (I7MH) and user_version is 1.
- See schema.sql for the complete DDL. The header table has exactly one row, singleton 1. Its document_id agrees with the root project. The root column refers to the digest of a project.v1 object.
- For raw data nbytes equals the byte length of the payload. Each digest is the 64 lowercase hex characters of SHA-256 over the concatenation below. Zero means a single NUL byte. Package identity does not depend on SQLite page order.

```text
ASCII("i7mesh/v1") || 0x00 || ASCII(kind) || 0x00 || data
```

Objects are immutable. Verify the raw digest before decoding. Hash the stored JSON bytes as received. The writer here uses UTF-8, sorted object keys, compact separators, escaped non-ASCII and finite numbers. Another writer must preserve the original bytes to preserve the digest. This profile does not define cross-language canonical JSON for rewritten records.

## References

The refs field in each JSON object maps local aliases to object digests. The structure below describes one scene with two distinct definitions.

```text
header.root
  project.v1
    refs.main -> scene.v1
      refs.plate  -> part.v1 -> refs.surface -> polygon.v1
      refs.edited -> part.v1 -> refs.surface -> polygon.v1
```

- project.v1 has document_id, active (an alias in refs), axis RH_Y_UP, length m, display mm and requires naming polygon.v1.
- scene.v1 has scene_id, refs and an ordered nodes array. Each example node has a UUID id, display label, parent (null for the three roots), a part alias, a 16-number matrix and a pin. A non-null pin has an asset UUID and revision equal to the digest of the referenced part. A local part has a null pin.
- Matrices use column-major order with column vectors, translation at offsets 12 through 14, distances in meters. Root placement is its world matrix. Composition multiplies parent world by child local. Display-unit fields are explicitly suffixed.
- part.v1 has shape_id, label, refs.surface, bore_mm, side_mm, thickness_mm, origin, hole_axis and source. The dimensions describe the baked fixture. Their numeric values are metadata. Altering them alone does not recalculate a mesh.
- The file root is distinct from a server commit. A server could publish a new revision retaining an old root. Never select an updated part by name on open.

## polygon.v1

All integers are unsigned little-endian, doubles are IEEE 754 binary64 little-endian. No alignment padding. Coordinates are meters. ID zero is reserved. IDs are scoped by shape and element domain. The fixture writer uses dense, one-based IDs. The product design allows gaps and needs an allocator high-water mark for edited shapes.

| Offset | Type | Value |
|---|---|---|
| 0 | 4 bytes | ASCII I7PG |
| 4 | u16 | version 1 |
| 6 | u16 | flags 0 |
| 8 | u64 | vertex count V |
| 16 | u64 | edge count E |
| 24 | u64 | face count F |
| 32 | V times 32 bytes | vertex ID u64, x y z f64 |
| 32 + 32V | E times 24 bytes | edge ID u64, lower and higher endpoint IDs u64 |
| 32 + 32V + 24E | F variable records | face encoding below |

A face consists of its ID (u64), loop count (u32), then that many loops. A loop consists of corner count (u32) and that many tuples of corner ID, vertex ID, outgoing edge ID (three u64 values). A loop closes implicitly. Outgoing edge endpoints must match this vertex and the next vertex. Exterior winding is counterclockwise as seen from the outward side. Reserve the first loop for the exterior and subsequent opposite-winding loops for holes. The first Python reader only accepts one loop per face; i7mesh keeps inner loops through load and save, but cannot draw or export them yet and says so. The bore in this fixture is made from actual inner-wall quads and the annular top and bottom are divided into quads.

Each sample polygon object is 24,608 bytes = 32 + 128 × 32 + 256 × 24 + 128 × (8 + 4 + 4 + 4 × 24). There are 512 corners. Each solid has Euler characteristic 128 - 256 + 128 = 0. A full reader should verify one incident fan per closed manifold vertex, nonsingular geometry and intersections in addition to the example checks.

## What i7mesh adds

Everything here is optional. A file that uses none of it has only the fields above, and both fixtures are saved back with every record unchanged. Fields marked *optional* can be ignored by a reader; the one addition that cannot is named in `requires`.

### project.v1

- `display` may be `mm`, `cm`, `m`, `in` or `ft`. Coordinates stay in meters.
- `requires` lists the features a reader must know. i7mesh knows `polygon.v1` and `group-nodes.v1`, and refuses a file that lists anything else, naming it. It also refuses another axis, length, file version, codec, or a newer kind of a record it has to read (`scene.v2`).
- `refs` may hold other scenes. Only `active` is opened; the others are kept.

### scene.v1

The order of `nodes` is the order under each parent; a child may come before its parent. i7mesh writes parents first. Aliases in `refs` have no meaning of their own; new ones are the shape UUID.

| Node field | Value | Written when |
|---|---|---|
| `part` | null for a node without geometry; needs `group-nodes.v1` | group or datum |
| `kind` | `group` or `datum` | `part` is null |
| `hidden`, `locked` | true, *optional* | set on the node itself |
| `channels` | the editable placement, *optional*, below | the matrix alone would not bring it back |

`channels` has `translation`, `rotation`, `scale`, `shear`, `pivot`, each three numbers: meters, radians, factors, factors (xy, xz, yz), meters. `matrix = T(translation) T(pivot) Rz Ry Rx H S T(-pivot)`, with H the unit upper triangular shear. The matrix is what counts. Channels that do not give the same matrix (within 1e-9 of its largest entry) are ignored with a warning, so a program that changes only the matrix is safe.

| Scene field | Value | Written when |
|---|---|---|
| `materials` | list of `{slot, name, color}`, color sRGB 0 to 1, *optional* | it is not the single default: slot 0, `Default`, 0.62 0.64 0.67 |
| `sets` | saved selections, name to list of `{node}` or `{node, component: {vertex, edge or face: ID}}`, *optional* | there are any |

IDs are JSON integers and may be above 2^53.

### part.v1

- `refs.attributes`, *optional*: a `polygon-attributes.v1` record for `refs.surface`.
- `primitive`, *optional*: the creation inputs while they still describe the mesh, for instance `{"kind":"box","axis":"y","width":0.04,...}` in meters. The polygon is the geometry; the inputs only allow editing them again.
- `cut_faces`, *optional*: the faces that the last boolean made inside the cut, as rows of ids `[[first, last], ...]` in rising order. Only a help for selecting them.
- `boolean`, *optional*: the polygon is the result of a live boolean, below.
- Other fields, such as `bore_mm`, belong to whoever wrote them. They are kept as they are when the part is edited.

#### Live booleans

`refs.surface` and `refs.attributes` have the last result, like those of any other part. What it is made of is beside it: `refs.boolean_base` and, if there is one, `refs.boolean_base_attributes` are the mesh before the cuts, and `boolean` is

```
{"version": 1, "target": node id,
 "result": digest, "result_attributes": digest or null,
 "primitive": creation inputs of the mesh before the cuts, or null,
 "steps": [{"node": node id of the cutter, "kind": "union" | "difference" | "intersection",
            "surface": digest, "attributes": digest or null, "matrix": 16 numbers}, ...]}
```

`steps` are applied in their order. `result` and `result_attributes` repeat the records of the polygon. `surface`, `attributes` and `matrix` of a step are the mesh of the cutter and its placement in the space of the target **when the result was made**; they are missing when that is not known. Such a part has no `primitive` of its own. Digests in `boolean` are not references: the records do not have to be in the file.

A reader that knows nothing of this keeps the fields and may change anything else. So i7mesh compares when it opens a file, once all nodes are known, and the first row that fits counts:

| Found | Then |
|---|---|
| `version` above 1, or something malformed | an ordinary mesh, with a warning; the fields stay in the file |
| the node `target` is gone or uses another part | an ordinary mesh |
| `refs` have other digests than `result` and `result_attributes` | an ordinary mesh, with a warning: somebody has edited it |
| a cutter is gone or has no mesh | an ordinary mesh with the cuts, with a warning |
| the cuts form a ring | everything in the ring is an ordinary mesh, with a warning; what is only cut by something in it stays live |
| a cutter has another mesh or, seen from the target, another place | live; computed again after opening, with a warning |
| everything agrees | live, and nothing is computed |

A file can be saved at any time, also while a result is being computed or when it has failed. It then has the last result, and the comparison finds that it is out of date. Saving warns about that, because an older version shows this result as if it were the present one.

Nothing of this is in `requires`, because the polygon is right without it. **Version 0.1.6 and older open such a file, but show the cutters as ordinary meshes and export them too.** Hide the cutters or bake the boolean before giving a file to somebody with an older version.

### polygon-attributes.v1

What `polygon.v1` has no place for. It is a separate record so that older readers can open the geometry and polygon digests do not change. Written only when there is something to say. Same number encoding as `polygon.v1`.

| Offset | Type | Value |
|---|---|---|
| 0 | 4 bytes | ASCII I7PA |
| 4 | u16 | version 1 |
| 6 | u16 | flags 0 |
| 8 | 64 bytes | digest of the polygon record it belongs to, lowercase hex |
| 72 | 4 times u64 | next free ID of vertices, edges, faces, corners |
| 104 | u64 | hard edge count H |
| 112 | u64 | count M of faces with a material slot other than 0 |
| 120 | u64 | count U of corners with a UV |
| 128 | H times 8 bytes | edge ID |
| 128 + 8H | M times 12 bytes | face ID, material slot u32 |
| 128 + 8H + 12M | U times 24 bytes | corner ID, u and v f64 |

IDs in each list rise strictly and exist in the polygon. The four high-water marks are above every ID present; without this record they are the highest ID plus one. When the digest names another polygon record (a program replaced the geometry but not the attributes), the record is ignored with a warning.

### Limits and checks on opening

- Component IDs and high-water marks are at most 2^62. Nodes are nested at most 1024 deep.
- Counts are compared with the bytes that are left before memory is reserved. All payloads together cannot be larger than the file.
- `objects` and `header` must be plain tables, without views, triggers or computed columns. The file must be closed: write-ahead mode, or a `-wal` or `-journal` file with content beside it, is refused.
- Every record reachable from the root is checked against its digest. References of records of unknown kinds are followed when they are JSON objects with `refs`.
- Open or non-manifold meshes are valid content and load normally.

### Saving

- The new file is a temporary one in the same directory. It is reopened with all checks and compared with the document, flushed, and then renamed over the old file. On any failure the old file stays and the temporary one is removed.
- Records that did not change are written with their old bytes. In changed records, fields and references i7mesh does not know are kept. Records nothing refers to any more are left out.
- JSON is written with sorted keys, no spaces, escaped non-ASCII, whole numbers without a fraction and other numbers in the shortest form that reads back to the same double. The same document always gives the same root digest.
- A pin whose part has other content than the pinned revision is not written, and the save reports it.
- The document UUID stays the same on Save and on Save As.

## Exchange formats

| Format | Direction | Kept | Not kept |
|---|---|---|---|
| OBJ | out | polygons, UVs, material names, normals of shapes with hard edges, loose edges | hierarchy, colors (no mtl file), component IDs |
| OBJ | in | the same; hard edges are recovered from the normals | colors, smoothing groups, curves |
| STL, binary or text | out | triangles in world space | everything else |

- Neither format records a unit. Both ask for one and note it in a comment or the header.
- Objects are written in world space with +Y up. The winding is reversed under a mirrored placement, so the outside stays out.
- Exporting the scene writes what is shown. Exporting chosen nodes writes them even when hidden, and what is shown below them.
- STL reports meshes that are open or inside out, and rounding far from the origin.
- OBJ import makes one object per `o`. In a file without `o` it makes one per `g`, but groups that share vertices stay one object. A bad number or index stops the import with its line; repeated corners, loose vertices and unknown statements are left out and reported.

## First Rust conformance run

1. Open read-only and validate identity, required types, count limits, references and object lengths with checked arithmetic.
2. Walk the project root, loading each unique part and mesh once. Confirm the middle node switches from pinned to local and the outer node IDs and transforms are unchanged.
3. Recover directed uses, edge pairs, Euler characteristic and the signed volume using the stored coordinates. Compare within 0.000001 cubic mm of expected.json. This tolerance is a fixture check only.
4. Round-trip the unmodified polygon bytes exactly. Preserve raw JSON for unchanged records. Generate a new root for the changed state and load the output from an independent process.
5. Reject an unsupported required record, corrupt digest, unresolved dependency, nonfinite component, invalid face index or truncated tail. Preserve the last good snapshot on all errors.
