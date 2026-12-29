# Furnished apartments from a plan file

A plan file describes one apartment: measured walls and openings, finishes, and the real furniture
placed in it. Lumen checks it against the source drawing, builds the scene, dresses the rooms and
chooses a photographer's viewpoint for each one:

```bash
# Check the plan and draw a horizontal section of what was built
cargo run --release --example plan_view -- --plan scenes/example-one-bedroom.plan.json --output renders/plan.png
# One photograph per room: renders/flat-bedroom.png, renders/flat-bathroom.png...
./target/release/lumen-rs --plan scenes/example-one-bedroom.plan.json --room all \
  --width 1800 --height 1200 --samples 256 --denoise --output renders/flat.png
# Walk around
./target/release/viewer --plan scenes/example-one-bedroom.plan.json
```

`--room Bathroom` renders a single room. Without `--room`, the view is the plan's own `camera`.
`--denoise` applies an AI filter to the finished path-traced image; the unfiltered image is kept
beside it with the suffix `-raw`. Without it, the image is path tracing alone.

Two complete files are in `scenes/`: `nantes-apartment.plan.json`, transcribed from a published plan
(also the `nantes-apartment` preset), and `example-one-bedroom.plan.json`, with invented dimensions.
A plan passed with `--plan` is read at run time; the two Nantes presets are compiled in, so rebuild
after editing them.

## Prepare the models once

Furniture and decoration are never generated. Every object is an existing 3D model listed in
`assets/models/plan-models.json`, with its product, source, license, exact size and SHA-256. Wall and
floor materials are listed in `assets/textures/surfaces.json`. Most files are downloaded on your
machine and stay in `.runtime`:

```bash
/Applications/Blender.app/Contents/MacOS/Blender --background --disable-autoexec \
  --python-exit-code 1 --python scripts/prepare-plan-models.py
```

Add `-- lisabo-chair oak-boards` to prepare only some models or surfaces. A plan that uses a missing
model stops with an error naming the item, the model and this command.

- **IKEA** models are product-viewer files. They come with no redistribution or commercial license.
- **BlenderKit** models are royalty-free under the BlenderKit license, which does not allow
  redistributing the files themselves.
- **Poly Haven** and **ambientCG** files are CC0.

To add a model, add a record to the manifest with its download address, SHA-256 and
`dimensions_m` (width, height, depth), then run the script. It refuses a file whose checksum or size
differs, and any material it cannot translate faithfully. The front of a model must face +Z.

## Coordinates

Metres. X runs to the right of the drawing, Z runs **down** the drawing, Y is up. The floor is at 0.

## Fields

Unknown fields are refused, so a spelling mistake cannot pass unnoticed.

| Field | Content |
| --- | --- |
| `name`, `units`, `ceiling_height` | `units` must be `meters` |
| `source` | Author, project, address, pages, status and the list of `assumptions` |
| `rooms` | See below |
| `separations` | Optional lines `start`/`end` where an open space changes room without a wall |
| `open_air` | Optional points `[x, z]` of enclosed spaces without a ceiling: loggias, patios, walled terraces |
| `drawing` | What the source drawing says, see below |
| `clear_zones` | Optional named rectangles where nothing may stand, such as a hall |
| `camera` | `from`, `target`, vertical `fov` in degrees |
| `finishes` | Optional named materials, see below |
| `environment` | Optional, see below |
| `lights` | Optional `downlight` (`position`, `radius`, `emission`) or `sky_panel` (`min`, `max`, `height`, `emission`) |
| `walls` | See below |
| `furniture` | See below |
| `dressing` | `false` to leave out the automatic dressing |
| `mood` | Optional colours of the whole home, an `id` of `assets/textures/moods.json`; `lin` by default |
| `railing` | Along stairs and holes: `bars` (default), `glass` or `none` |
| `levels` | Optional, for a home on several levels, see below |

**Rooms** have a `name`, the `source_area` written on the drawing and a `label`, any point inside the
room. Their outline is not written down: it is found by filling the space between the walls. `floor`,
`walls` and `ceiling` name a finish for this room only. `skirting` forces or removes the skirting,
which every room has by default except along tiled walls. `kitchen` is the place, in an open room,
where the drawing has the kitchen: automatic furnishing puts the units there. `area_note` explains an area that differs
from the drawing.

**Walls** run along X or Z from `start` to `end` on their centre line, with a `thickness`. Each of
their `openings` has a `name`, a `kind`, an `offset` from the start, a `width`, and `bottom`/`top`
heights:

| Kind | Meaning |
| --- | --- |
| `glazing` | Window or French window; `leaves` is the number of sashes |
| `door` | Interior door. `swing` is the side it opens to (`left` or `right` when walking from start to end), `hinge` the end that carries the hinges (`start` or `end`), `open` its angle, 85° by default |
| `entrance` | The front door, closed |
| `passage` | A bare opening |

Doors and windows are real models too, resized like a joiner would: profiles keep their section.
`panels` paint or clad part of one face: `finish`, `side`, `offset`, `width`, `bottom`, `top`.

**Finishes** have a linear `color`, and optionally a `surface` from `surfaces.json`, a `roughness`
and `turned` to lay it a quarter turn round. The names `walls`, `ceiling`, `floor`, `trim`, `frames`
and `door` replace the defaults; any other name can be used by a room or a panel.

A finish without a color takes the one that the mood gives to its name. `tiles`, `wall-tiles` and
`splashback` without a color are entirely those of the mood: `"wall-tiles": {}` is enough. A room
whose `walls` are tiles is a bathroom: only the walls that water reaches are tiled.

**Environment.** By default the windows show a photographed street, which also lights the rooms with
its own sky and sun; the panorama is turned so that the sun enters by the largest windows. `map`
chooses another one: `file` (in `assets/environments` or `.runtime/assets/environments`),
`intensity`, and `sun_from`, the plan direction of the sun in degrees (0 = right, 90 = bottom).

**Furniture** items:

| Field | Meaning |
| --- | --- |
| `id` | Unique name, used in error messages |
| `model` | Identifier in the manifest |
| `position` | Centre of the drawn outline, `[x, z]` |
| `yaw` | Degrees. 0 faces down the drawing (+Z), 90 right (+X), 180 up, -90 left |
| `drawn` | Width and depth measured on the drawing, along the model's own axes |
| `height` | Height to order, for a model sold in several heights |
| `support` | `"floor"` (default), `"wall"`, `"ceiling"`, `{"on": "id"}` or `{"within": "id"}` |
| `elevation` | Height of the base. Required on walls and `within`; otherwise deduced |
| `substitution` | Why the model may differ from the drawn size; repeated in every report |

A model whose manifest record has `stretch` axes is made to the `drawn` size, as a made-to-measure
kitchen unit would be: handles, legs and profiles keep theirs. Any other model keeps its real size.

`on` finds the surface below the item, so a vase lands on its table. Give an `elevation` to choose a
lower surface, such as a shelf. `within` is for built-in items, such as a sink in a worktop.

## Several levels

A house, a duplex or a flat with a mezzanine lists its levels in `levels`, from the lowest up. Each
one then holds its own `level` (its name), `ceiling_height`, `rooms`, `walls`, `separations`,
`open_air`, `drawing`, `clear_zones`, `lights` and `furniture`; the other fields stay beside
`levels` and hold for the whole home. All levels share the same origin.

| Field of a level | Content |
| --- | --- |
| `elevation` | Height of its floor above that of the lowest level. Deduced when it is missing |
| `stairs` | Stairs that go up to the next level: `name`, `path` (the line one walks on, from the first riser to the edge of the floor above), `width`, and optionally `steps`, `flat_corners` and `hole` |
| `voids` | Named rectangles without a floor, open to the level below: a mezzanine is a level with a void |
| `roof` | `slopes` (`low`, a point of the low line, `rise`, the way up along an axis, `height` at the low line, `pitch` in degrees), `windows` lying in them (`name`, `center`, `width`, `length` up the slope) and `thickness` |

One needs 0.80 m of free floor before the first step and after the last one. Living areas leave
out the floor under less than 1.80 m, as the French law does.

## The drawing

```json
"drawing": {
  "image": ".runtime/reference-plans/flat.png",
  "origin": [227.9, 244.2],
  "pixels_per_metre": 186.83,
  "dimensions": [{ "text": "3,20", "length": 3.2, "at": [1.5, 2.0], "axis": "x" }]
}
```

Copy **every** printed dimension. `at` is any point crossed by the dimension line and `axis` its
direction. Each one is measured again on the built walls. `height` is the height of the measure,
1.4 m by default: above the sills, so a point inside a facade measures the window.

With `image`, `origin` (pixel of the plan's origin) and `pixels_per_metre`, `plan_view` also lays the
built walls over the drawing. It prints the share that follows it and lists what is built but not
drawn, and what is drawn but not built.

## Checks

A plan that disagrees with its drawing is not rendered. Loading fails, naming the items and the
figures, when:

- a built length differs from a printed dimension, or a room from its written area;
- a room is not closed, or two labels fall in the same room;
- a piece of furniture differs from its drawn outline, unless a `substitution` says why;
- an item goes more than 1 cm into a wall or stands outside every room;
- two items occupy the same space, unless one is declared `within` the other;
- an item stands in a doorway, in the swing of a door, before a French window or in a clear zone;
- an item floats, or a wall-mounted item touches no wall;
- a model or a support is unknown, or a model has not been prepared.

Placement problems are listed together. An unknown or missing model, or an item with nothing below it,
stops loading at once and is reported alone.

A chair may slide under a table: the real surfaces are compared, not only their bounding boxes.

## Automatic furniture

A plan without furniture gets the best arrangement that Lumen finds under written rules: see [how an
empty plan gets its furniture](arrangement.md). One that shows some is left as drawn. Set `"arrange"`
to `true` to complete such a plan, or to `false` to keep an empty home empty.

## Automatic dressing

A plan shows walls and large furniture, not what makes a home look lived in. Lumen adds switches,
sockets, curtains, rugs, pictures, plants, lamps, cushions, table objects and bathroom fittings from
the kinds listed in `assets/models/dressing.json`. Each addition is a real model, goes through the
same checks as the furniture and leaves a passage of 0.70 m; one that does not fit is left out.
Rooms without a window get recessed ceiling spots, switched on.

`plan_view` lists these additions after `dressed with`. They are staging, not information from the
plan. Set `"dressing": false` to show only what the plan contains.

## From a plan to this file

The [Mac app](../README.md#mac-app-for-estate-agencies) reads a PDF, a scan or a photograph and
proposes walls, openings, names and areas, which someone corrects and approves on screen before
the home is built. It leaves the furniture of the drawing out, and finds [its own
arrangement](arrangement.md).

To follow a drawing down to its furniture, a person or an assistant transcribes the plan; the
checks above then compare the result with the drawing.

**A vector PDF** gives exact coordinates. Extract its lines (for instance with `mutool draw -F trace`
or `pdftocairo -svg`), find the points per metre from two printed dimensions in different directions,
and read walls, openings and furniture outlines from the lines themselves. Rasterise the page for
`drawing.image`.

**A scan or a photograph** must first be straight: correct the rotation, and the perspective of a
photograph. Printed dimensions take precedence over measured pixels.

Then:

1. **Set the scale** from one printed dimension and check it on others, in both directions.
2. **Choose the origin** at the inner corner of the top-left room.
3. **Copy every printed dimension and area** into `drawing.dimensions` and `rooms`. Do this before
   writing the walls: they are the test the walls must pass.
4. **Write the walls**, outer ones first, overlapping at corners so no light leaks.
5. **Add openings** by distance from the wall's start, with the hinges and swing of every door.
   Sill and head heights are rarely on a plan: write them down as assumptions.
6. **Run `plan_view`** and correct until every dimension passes and the overlay agrees.
7. **Place furniture.** Give each item the centre and the size of its drawn outline, and choose a
   model of that kind. Do not move an item to make a model fit: choose another model.
8. **Run `plan_view` again**, then render every room.
