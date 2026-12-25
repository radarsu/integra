# Settlements as data

Settlement recipes (`crates/settlement`, JSON): towns planned on generated land and built in a style the game supplies.

Towns are planned, not placed. A settlement recipe (`crates/settlement`, JSON) is a town: its
core, kinds of road, how its streets grow, districts, building archetypes, what it gathers where,
landmarks, small things about its streets and the materials of all of it. Planned on a generated
`Land` with a seed, it makes sense of the ground it stands on:

```text
Land ─► core (plaza; its landmarks claimed) ─► exits through the lowest passes ─► resource sites ─► hilltop/lookout sites
     ─► streets grow (nearest the core first) ─► loops close dead ends      (every road graded into the land as it is built)
     ─► protected views ─► centrality ─► landmarks on roads (gates) ─► lots: district · frontage · archetype · foundation
     ─► buildings ─► ways that serve nothing taken up ─► bridges ─► enclosure runs ─► furnishings ─► life
Planned { land (graded, painted), town } ─► scatter_avoiding(town.built) ─► the map's props
```

- **Logic, not dice.** Every road is the cheapest way over the land for its kind (searched on a
  2 m grid in sixteen directions, so it can hold a grade across a steep slope): a grade it may
  not exceed, stairs above it where the kind allows, bridges over water at a price, a discount
  along roads already built so routes merge into trunks. Main roads leave through the passes;
  streets reach the resources (timber at the forest's edge, stone under the cliffs, fish at the
  shore nearest the core, fields on flat damp meadow), the landmarks on the heights and every
  part of town. Each road is smoothed, profiled within its grade and graded into the ground, so
  the next one meets it at its height. Districts follow from how far a lot is from the core
  *along the roads*, which road it fronts, the slope, the shore, the height and the resources
  near it; floors rise towards the core. Every way is there for a reason: once the lots stand,
  the roads that serve nothing (no building fronting them, no place they lead to, no link the
  town needs) are taken up again and their land given back (`prune`, `integra_settlement::prune`).
- **Composed for the eye.** Districts say how their buildings front the road (`frontage`:
  detached, a continuous `row` past each other's eaves with party walls between, or
  `courtyard` blocks of a main building and wings round a court behind a gated front) and what
  closes their plots to the street (`enclosure`: a wall, fence or hedge run along the road's edge
  before a group of buildings fronting it, never along land nothing is built on, gapped at
  junctions, before every door and at a gate cadence), and paint a
  `yard` round each building. A road kind may be a `pier` (lots front it over the water, each
  house on piles with a landing to it) and a growth pass may grow from the shallows (`water`),
  so a lagoon town grows over the water; its `paving` (flagstones, stepping stones, boardwalk,
  earth) is presentation laid within `PROUD` of the graded road. The recipe's `composition`
  keeps the core landmark's views open (corridors under the sightlines from round the plaza and
  along the roads in, free of lots and trees), bends long straight streets at a cadence, lets
  each road in find its own way (`direct_exits`), and records each lot's wealth tier by
  centrality (`Lot::wealth`); landmarks on the heights may be sited where the town sees them
  (`seen`) (`integra_settlement::compose`, `enclosure`).
- **Foundations from the ground.** A footprint on near-level ground is levelled into a pad, on a
  moderate slope cut into a terrace with retaining walls, on a steep one set on a deck of stilts,
  over shallow water on piles. So towns climb mountainsides and stand over lakes. A landmark's building
  placed by hand (`Place::Spot`) is fitted to the land the same way, stands on a `floor` of its own, or
  is `loose`: set down on the ground as it lies by then, with no foundation, nothing graded and
  nothing painted (a cart, a lamp on its foot).
- **Planned here, built in a style.** Where every building stands, its footprint, foundation,
  floor level and how tall it may grow are planned by the engine; what it is built as is the
  town's `Style` (`integra_settlement::Style`), which the game gives to `Settlement::plan`. A
  recipe names its archetypes' forms and interiors, its furnishings' items and its fittings (the
  materials a style needs beyond an archetype's own) in the style's words, and the style checks
  them (`Style::check`), tells the planner what a form needs (`FormTraits`: a doorway whose way
  out is kept clear, standing over a road as a gate does), builds each plot with a `Builder`
  and places the recipe's furnishings. The engine gives a style what to build with
  (`integra_settlement::forms`): the building's frame, pieces, records and presentation hooks, convex solids
  (prisms, cone facets, beams, octagons), tapered boxes and upright discs, and the measures they
  are laid out by (`divide` a span into bays, `spaced` blocks end to end, `rects_overlap`,
  `subtract` a box's hole), foundations and stairs, and the roof solver
  (`forms::roof`: wings of a rectilinear footprint, joined in valleys or abutting, each side a
  piecewise-planar section, so curved roofs are a few exact slabs; its `Surface` hook carries the
  curve to presentation); `Blocks` is its own style, every
  archetype a plain block, what tools preview a plan with (`integra terrain --settlement`). Shinobi
  Society's style is a crate of the game's, whose forms interpret an architectural
  language the recipe names (`"language"`, a data file of the game's: how buildings are massed,
  walled, roofed and ornamented).
- **Pieces and decor.** What a style builds are **pieces**, convex hulls of a material (a box, or
  a box cut by up to six planes: a gable is its box and two slopes, a hip four, a round wall
  segments of a ring, its roof cone facets, a bridge's deck a mitred slice per metre) resting on
  earlier ones: what rules collide with, what is drawn (from the hull's faces) and what breaks, in
  the same model as the game's structures. **Decor** is only thin detail on them (framing, sills,
  window panels, the steps inside a stair, a railing's bars), never more than `PROUD` out of its
  building's pieces, so nothing seen is walked through and nothing unseen is walked into (a test
  over every biome's valley holds every town to it); hidden pieces are lattices
  only (railings, fences, bracing, a stair's ramp, open furniture), drawn by decor inside them.
  Soft decor is walked through: crops, curtains, bedding. Road stairs are steps drawn at or
  under the graded road, which is what is walked on; bridges are the engine's own (decks on posts
  with railings).
- **Rules, then looks.** Planning makes only what the rules read: pieces, storeys, doors,
  stairs, windows, anchors. Decor is not planned: while a style builds a building
  (`Style::build`) it leaves **hooks** for its presentation (`integra_settlement::dress`: a
  `Hook` holds a `Dress`, a named type such as `forms::Steps` or a style's own, or a closure,
  with what it needs of the rules geometry it decorates: pieces by index, a window's index, a
  flight's frame). Only clients and tools **dress** a building (`Settlement::dress`, which runs
  `Style::dress`: by default its hooks in order), lazily, a chunk at a time as it comes near the
  camera, with any float math; randomness comes from the building's stable key
  (`Dresser::random`), so every client draws the same town. Dressing yields `Dressed`: decor,
  each with the piece it goes with (drawn while that piece stands, so a damaged building keeps
  the decor of what still stands), and each window's panels by its window. The server never
  dresses, nor does a browser's page (its workers do, which hold the map with its hooks; a town
  handed over has none: `Settlement::bare`); the fingerprint, collision and every rule see none of
  it.
- **Set dressing by rules.** After the style, `Settlement::dress` runs the recipe's own
  `"dressing"` (`integra_settlement::dressing`) over each building on the land it was planned
  on: rules that find their contexts on the planned town (wall feet and faces, doorways, eaves,
  ridges and roofs, sills, the street a lot fronts, its corners and edges, yards, the plaza, the
  water's edge, a road's stairs, a bridge's ends), keep to buildings by tags (purpose, district,
  wealth, the road fronted, foundation), place soft kits and clusters of them by density and
  spacing in layers (permanent, the day's state, story vignettes), keep the ways and doorways
  clear, and leave marks (decals), growth (ivy by space colonisation over a wall's face, moss),
  emitters and lamps. A town's look is its rules; no rule knows the biome.
- **Buildings are walked into.** Every storey is a room over a floor (`Storey`); a doorway is an
  open hole through a wall at least 2 m by 3 m (`Door`), nothing drawn in it; a storey above is
  reached by a straight stair (`Stair`, built with `forms::Flight`): a ramp through its steps'
  nosings no steeper than 40°, under a stairwell cut in the floor above long enough for a 1.8 m
  body's head. Every window is recorded (`Window`: its wall, its hole, its outside; its panels
  are its presentation's, `Dressed::panels`, drawn slid apart while a body passes):
  a game lets a body through it by an interaction, and to everything else it is wall. The town
  lists each kind building after building, so a building's own are a range of each list, kept
  on it as its pieces and hooks are (`Building::{storeys, doors, stairs, windows}`, with
  `Building::storeys(&town)` and the like for the slices): nothing asks for a building's rooms
  by scanning the town's. No two
  buildings' pieces overlap: a style asks the planner what is built already
  (`Builder::hits_built`) and keeps out of doorways, both answered from a grid of 8 m buckets kept
  current as each building is finished (`Planner::end`, `Planner::append`); it becomes the town's
  index.
- **Referenced, not sent, like terrain.** A town is regenerated from its recipe and the map's
  seed by every process, bit for bit (the terrain's math rules; `Settlement::fingerprint` is what
  a cross-target check compares), and kept with the map. An untouched town costs no snapshot bytes; its pieces are found
  through a spatial index (8 m buckets), so collision asks only about what is near: a region
  (`Settlement::pieces_in`), a segment (`pieces_along`) or a point of the ground
  (`pieces_at`: what stands over it, a borrowed bucket), so a game keeps no index of the town of
  its own. A building is found by its stable key (what a game's edits name it by) through a
  sorted table the town keeps (`Settlement::building_by_stable`), a town handed over included.
- **What players change is laid over the plan** (`integra_settlement::standing`), copy on write:
  a game's `Edits` name each building it changed and what of it is the game's now (its own
  pieces by index while it stands where the plan has it, `Edit::Pieces`, or all of it once it
  left there or is gone, `Edit::Whole`) and the held forms it stands (a raised form in place of
  its base); `Standing` (a plan and its edits) asks the index what is near a region, along a segment or
  over a point (`within`, `along`, `tops_at`, `first_overlapping`, `clear_except`) and leaves
  out what no longer stands as planned, and `hidden` is what a drawing of the plan leaves
  out. A changed building is a destructible structure (`Settlement::blueprint`: its pieces as an
  `integra_structures::Blueprint` placed where they stand, each of the game material the recipe's
  is treated as, the rubble each leaves the game's policy, given whether the piece is low);
  pieces the game keeps no state for stand whole (`integra_structures::states`). An untouched
  town is no edits: nothing kept, nothing sent.
- **Engine and game.** `integra-settlement` knows roads, lots, foundations, archetypes and
  materials by name, and what a material is `"as"` to the game; the game names them
  (in its data's town recipes), builds them in its style, maps materials to its own
  (health, burning) and decides what touching a building does. Life is data too: homes with residents, workplaces,
  gathering places, pastures and wild places (`Anchor`s) for the people and animals to come.
- **Feedback is part of the format.** `integra terrain BIOME --settlement TOWN --map --view`
  reports roads by kind (ground, stairs, bridges), lots by district and foundation, buildings by
  archetype, residents and per-stage timings, and draws the plan from above and in 3D (its
  buildings as `Blocks`).
- **A showroom of a recipe's buildings** (`integra_settlement::showroom`): every archetype
  built alone on flat ground, on its smallest footprint, facing the viewer, in the game's style,
  measured (storeys inside their walls, stairs, doors, windows, height) and drawn as floor plans
  cut 1.5 m over each storey; one that may be raised is built again as its raised form. Its
  recipe is the town's with only the buildings left in it, every field of a recipe decided by
  name there (a field a recipe gains does not build until the showroom says what to do with it);
  a game judges each building with a hook of its own (Shinobi Society: its homes brief,
  `integra buildings`).
