# How an empty plan gets its furniture

A plan often shows walls and names of rooms, and nothing else. Lumen then furnishes the rooms
itself (`src/scene/plan/arrange.rs`). It does not follow a template: it compares every
arrangement of a room under written rules and keeps the one with the fewest compromises.

"Best" means best under these rules, among the furniture in stock, at a spacing of five
centimetres (ten in rooms over 28 m²). Someone may prefer another arrangement for reasons
that are not written here.

## The search

1. The name of a room says what it is for, and which sets it needs: a bed, a wardrobe and a
   desk for a bedroom; a sofa with its television and coffee table, a dining table, shelves
   and sometimes a kitchen for a living room. The number of bedrooms gives the household.
2. Every set is tried against every wall, in every direction. A place is refused when it
   covers a doorway, the swing of a door, a wall or the floor in front of the equipment.
3. The remaining places are combined by branch and bound. A branch is given up only when
   what already stands there costs more than the best complete arrangement, so nothing better
   is lost. A test compares the result with trying every combination. A quick search among some
   places of every kind, all over the room, then moving one set and two sets at a time, gives the
   first limit; places that leave no good one for another set go before the complete search.
4. Arrangements of equal cost are always chosen in the same order: a plan gives the same
   home every time.

In a large room used for everything (kitchen, bed, lounge and table), the two largest sets may still
have over a million pairs of places. The proof would take minutes, so the search stops at an
arrangement that no change of two sets improves. In the two rooms where a test compares them, it
is the one that the complete search finds.

The places of the first two sets are shared between the cores of the machine. A flat takes four to
ten seconds on an M1 Pro.

The result is kept in `.runtime/arrangements`, under a hash of the plan, the models and the
source of the arranger. Changing any of them starts the search again.

## The rules

Each rule has a least value, below which an arrangement is refused, and a wanted value, above
which nothing more is gained. In between, the shortfall costs `weight × (s + s²) / 2`, where
`s` goes from 0 at the wanted value to 1 at the least one: one large compromise is worse than
two small ones.

Distances, measured on the floor plan:

| Rule | Least | Wanted | Weight | Source |
| --- | --- | --- | --- | --- |
| Route between the doors and to the balcony | 0.80 m | 0.90 m | 8.0 | Accessibility order |
| Way to every seat, bed and cupboard | 0.55 m | 0.80 m | 4.0 | Common practice |
| Passage beside the bed | 0.50 m | 0.90 m | 5.0 | Accessibility order for the wanted value, common practice for the least one |
| Passage at the foot of the bed | 0.60 m | 0.90 m | 4.0 | Accessibility order |
| Free depth before a cupboard | 0.70 m | 0.90 m | 3.0 | Common practice |
| Room to sit down at the desk | 0.75 m | 1.00 m | 3.0 | Common practice |
| Room behind the dining chairs | 0.75 m | 0.91 m | 4.0 | NKBA |
| Passage between coffee table and television | 0.60 m | 0.90 m | 3.0 | Common practice |
| From the dining table to the lines that people walk between the entrance, the other doors, the kitchen and the balcony | 0 m | 0.40 m | 10.0 | Common practice |
| Space between pieces that do not belong together | 0.0 m | 0.45 m | 3.0 | Common practice |
| Work aisle before the kitchen units | 1.00 m | 1.20 m | 4.0 | NKBA |
| Room to step out of the bath or shower | 0.60 m | 0.80 m | 4.0 | Common practice |
| Room before the washbasin or the washing machine | 0.60 m | 0.80 m | 4.0 | Common practice |
| Room before the toilet | 0.50 m | 0.70 m | 4.0 | Common practice |

Qualities, graded from 0 to 1:

| Rule | Weight | Source |
| --- | --- | --- |
| Viewing distance suits the screen | 3.0 | SMPTE, THX |
| Windows beside the screen, not behind or facing it | 4.0 | INRS ED 6538 |
| Daylight from the side of the desk | 2.5 | INRS ED 6538 |
| Nobody walks between sofa and television | 4.0 | Common practice |
| The door is in sight from sofa and bed | 1.0 | Common practice |
| Dining table close to the kitchen | 2.5 | Common practice |
| Daylight on the dining table | 1.0 | Common practice |
| Seats at the table for the household | 14.0 | Needs of the household |
| Seats in the living room | 6.0 | Needs of the household |
| Bed for the sleepers | 16.0 | Needs of the household |
| Bedside tables | 6.0 | Needs of the household |
| Wardrobe for the sleepers | 12.0 | Needs of the household |
| Place to work | 8.0 | Needs of the household |
| Shelves and sideboard | 1.5 | Needs of the household |
| Furniture centred on what it faces | 0.8 | Common practice |
| No lost gap between furniture and wall | 0.8 | Common practice |
| Open floor | 0.6 | Common practice |
| Sofa with its back to a wall | 2.5 | Common practice |
| Coffee table in proportion with the sofa | 2.0 | Common practice |
| Length of worktop for the household | 12.0 | Needs of the household |
| Windows left to the living area | 4.0 | Common practice |
| Kitchen and toilet out of sight from the door | 1.5 | Common practice |
| Bath or shower for the household | 9.0 | Needs of the household |
| Washbasin for the household | 6.0 | Needs of the household |
| Washing machine | 5.0 | Needs of the household |
| Shoe cabinet in the hall | 2.0 | Needs of the household |
| Bed for two entered from both sides | 10.0 | Common practice |
| Kitchen where the drawing has it | 25.0 | The drawing |
| Furniture near what it goes with | 3.0 | Common practice |
| Island in a large open kitchen | 5.0 | Common practice |
| Bed and sofa away from the door: 60 % of the way from there to the farthest corner, or more | 5.0 | Choices |
| Wardrobe on the side of the door: 55 % of that way, or less | 2.5 | Choices |

The weights are choices of this project. So are the distances marked "common practice". The
others come from:

- **Accessibility order**: French accessibility order of 24 December 2015, for new homes. Lumen borrows its passage
  widths; it does not check that a home complies.
- **NKBA**: NKBA kitchen planning guidelines.
- **INRS ED 6538**: advice on screen work: windows beside the screen, never behind or facing it.
- **Choices**: a first series of 20 rooms, each shown in two arrangements to one person who did not
  know which one Lumen had made (29 December 2026). Wherever the bed or the sofa stood clearly
  farther from the door in one of the two, that one was preferred 16 times out of 17; the wardrobe
  was nearer to the door in 4 cases out of 4. The rules explained 11 of the 20 choices without
  these two, and explain 15 with them. That is not a proof: they were found in the same answers.
- **SMPTE, THX**: a screen should fill 30 to 40 degree field of view.

In the smallest toilets, one steps in right before the seat: when no place satisfies the
usual rules, the floor kept free at the door shrinks from 60 to 42 centimetres.

A bathroom that would lack its bath, its washbasin or its toilet is looked at again, closer: the
washbasin may be 55 or 50 cm wide, the bath may stand under a window whose sill is at 80 cm or
more, and one may step into it by one end only. A toilet between two walls takes the width that
they leave, down to 64 cm. A room whose drawn name mentions a kitchen has one, whatever the other
levels have.

The door of a room is the front door when it opens there, or else the one that leads to a hall or a
living room. That of an adjoining bathroom, and the one to the balcony, come last.

Under a roof, a kitchen may find no wall as high as a fridge. It then stands under the slope: units
only, 72 cm deep so that the tap clears the roof, with a fridge behind one of the doors.

## A use for every part of a room

The search above places what a room cannot do without. That alone would leave a large room half
empty, so rooms are furnished in two more ways (`src/scene/plan/arrange/fill.rs`):

- **For their size.** A living room calls for one seat at the table for every 5 m2 and one in the
  lounge for every 7 m2, within what the models allow. A studio is for one or two people: a bed for
  two, a sofa, and a table for two. From 30 m2 on, an open kitchen has an
  island. A bedroom next to a dressing room has no wardrobe of its own.
- **Zone by zone.** Further sets are added one at a time, each where it helps most: books near the
  seats, a sideboard near the table, an armchair with its lamp by a window, a desk, a second
  lounge away from the walls, a dryer beside the washing machine and cupboards above them, more
  wardrobes in a dressing room, shoe cabinets and a bench in a hall. An empty square metre, further
  than 0.95 m from any furniture or door, counts for 1.2 on the scale of the rules. A set stays only
  if it brings more than it takes from the passages, and it obeys the same rules as the others.

A level with its own front door and its own kitchen, and no stair inside, is furnished as a home of
its own. In a bedroom, a dressing room or a hall, ways may be a little narrower than elsewhere:
only those who live there cross them.

The inspection of a finished home (`src/scene/plan/inspect.rs`) reports any part of more than 3 m2
that nothing gives a use, in the rooms where people spend time. It also reports a room that lacks
what it is for: a studio without a kitchen, a bedroom without a bed, a bathroom without a shower.

## Colours, tiles and styles

The search places furniture; the mood of the home (`assets/textures/moods.json`) then gives it an
atmosphere. The rules are the same for every plan:

- One wall of colour in each room where people stay, behind the bed, the sofa or the desk.
- Handles, taps, shower profiles and the edges of tiles are of the same metal.
- In a bathroom, tiles cover what water reaches: up to the ceiling around the bath or the shower,
  1.20 m high behind the washbasin and the toilet, from corner to corner. The rest is painted.
- Tiles are laid one by one, with their own tone and slope. Their format is in `surfaces.json`.
- `models` lists what may replace the model that the search uses. A replacement must fit in the
  same place, and the home is checked again with it; otherwise the first model stays.
- At both ends of a stair, 0.80 m stay free. A plan that does not leave them is refused.

## Changes by hand

In the app, a home opens for changes with "Modifier l'aménagement". A piece can be moved, turned,
replaced, added or taken away (`src/scene/plan/changes.rs`).

- Each gesture goes through the same checks in three dimensions as the arrangement: walls, doors,
  stairs, slopes and the other pieces. One that does not hold is refused, with its reason.
- A piece that nearly fits is moved by at most 30 cm. A replaced piece keeps its back to the wall.
- The chairs follow their table, the bedside tables their bed, the units of a kitchen each other.
- Only the differences are kept, with the choices of the home. When the arrangement of Lumen
  changes, what was chosen by hand stays, and pieces that are now in its way go.

`assets/models/families.json` lists the models that replace each other, with their French names.
Their pictures are rendered with `walk_through models FOLDER MODEL…` in `mac/engine`.

## Checks on whole homes

Faults must not wait for someone to see them. Two examples try every home and fail when one is
wrong:

- `cargo run --release --example inspect_homes -- PLAN…` builds homes in full, stands in each room
  at three heights and looks everywhere: holes, faces seen from behind, surfaces in one another,
  rooms that nobody can enter and windows hidden by furniture.
- `cargo run --release --example change_homes -- PLAN…` moves, turns, replaces and takes away each
  piece. A home opened again with its changes must be the same, and one without them the first.

## See why

`cargo run --release --example plan_view -- --plan PLAN --check-only` prints the measures of
every room beside the wanted ones. The app shows them too: open a home, then "Pourquoi cet
agencement".
