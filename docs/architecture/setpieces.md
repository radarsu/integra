# Set pieces as data

Set pieces (`crates/setpieces`, JSON): small places composed along a road on generated land, each
where the land gives it a reason to be, and all of them one story.

A generated land has a natural history and no human one. A **book** holds what may have happened
there: the *things* a place is made of and how much room each takes, the *ways* trodden to them,
*pieces* (a wayside shrine, a charcoal burner's clearing, a toppled giant) and *tales*, the pieces
that belong to one story. Composed on a `Land` along its road with a seed, one tale becomes a dozen
places:

```text
Scene (land, growth, road, reserved) + Book + seed ─► a tale, by weight, of those told on such a road
  ─► beats: landmarks (what calls along the most of the road first, until they call along enough of it)
            ─► waysides, one every so many seconds ─► hidden places and nature's own, where the road is quietest
            ─► one more wherever a walker would still meet nothing new for too long
  ─► for each beat: every piece's sites scored on a 4 m grid ─► the best looked at closely (level, seen, hidden)
            ─► the tale's pieces race for it, by weight and by how good their site is
            ─► the winner's trail ─► its parts laid out, each on its own ground ─► or the next site, or the next piece
Composition { places, things, trails, clear, … }
```

- **A reason to be there.** A piece's `site` says how far off the road it lies (`road`), what it must
  be at (`near`: a cliff's foot, a shore, the outside of a bend, a crest, a hollow, the narrows, a
  pass, a wood's edge, a clearing), in what habitat (`niche`, as a scatter layer asks for it) and from
  how much of the road before it it must be seen (`seen`). These are scored, not merely allowed, and
  multiplied: level ground, a short way there, ground away from what is reserved. A site that is less
  than 0.4 of anything it was asked for is no site. A piece without one is left out and says why; its
  beat goes to the next piece, and a tale the land cannot tell whole gives way to another
  (`untold`), up to three. Nothing is forced.
- **Seen by a walker.** Sight is a ray over the land from eye height (1.6 m) to near a thing's top,
  dimmed by the crowns it passes through, from a place every 8 m of the road and both ways along it.
  A landmark must be ahead and in sight from the `share` it asks of the metres `before` it, and what
  is wanted of the next one is the road the first does not call along. A hidden place must not be
  *noticed* from most of the road past it: a thing is noticed when it is not hidden and its height is
  at least `pace.notice` of its distance. Waysides stand beside the road, on its side of the water,
  neither over nor under it, and take turns at its two sides.
- **Paced in seconds.** `pace` is in the walker's seconds, not metres: waysides one every
  `every` seconds (drawn anew for each, moved up to a third of the way to the next where the land is
  better there, two thirds where nothing nearer will do), so many landmarks, hidden places and
  vignettes. Landmarks are added, from the least of `landmarks` to the most, until they call along
  `calling` of the road, the way they call less. A landmark at the road's side is a wayside beat of its
  own, none is wanted hard by a camp or a waystone, and a wayside keeps its distance from what is
  passed before and after it. Then the road is walked in the mind, both ways: every place is noticed
  somewhere between as soon as it can be and as late. Where that may leave nothing new for more than
  `quiet` seconds either way, one more wayside is set, or a vignette where no wayside will do, and only
  where it breaks that silence. What lies between beats is otherwise left quiet. A tale that still leaves
  the road quieter than its pace, or called along less of it, counts as short of beats by as much, and
  gives way to the next as one with places missing does.
- **Framed.** Nothing is scattered in the gap between a landmark or a wayside and the road, nor within a
  piece's `open`: the woods close round a place, never in front of it.
- **Shown.** A landmark calls over the trees by its top; what it *is*, a walker is shown once, on purpose.
  From each side the composer looks for the 24 m of road (two and a half seconds at a sprint) from which
  the land leaves the landmark's upper part in sight, large enough and ahead of where the walker looks (some
  way on along the road, so into a bend and not off its outer side), and where the fewest crowns stand in
  the way: a `Sight`, kept in `Composition::sights`. Nothing the tale itself stands may be in it, before or
  after: a later place that would hide a landmark's sight is laid elsewhere (`Miss::Hiding`), a thing with a
  `crown` hiding as wide as that. The crowns in it are taken out of the wood once
  that is scattered (`Composition::open`), 260 m² of them at the most: a window, not a clearing. How good
  a view there is counts in how good a landmark's site is, and one that cannot be shown to who comes from
  either side is none: nothing calls from right behind a road's first bend, where only who leaves sees it.
- **Parts laid out by relation.** A piece's parts are laid in its own frame (+z the way it faces, +x
  to the right of whoever looks at it from there, one way or the other about at random): at a point,
  round a ring, along a row, beside an earlier part, strewn, along both sides of its trail, over it (a
  stair of gates), or at the trail's mouth by the road. Each thing is checked where it stands: off the
  road unless it `spans` it, out of the water unless its part `floats` (on it, or on its bed where the
  thing `wades`, in water no deeper than that), on ground that rises under it by no more than a quarter
  of its height, or than it says it `sinks`, over no edge, in nothing else and on no trail but one it
  spans; one that fails looks a little about, and a
  part that must be there and cannot gives the site up. A tale's looks differ by what the parts say
  may vary (`count`, `chance`, `missing`, `turn`, `loose`, `scale`, several `things` by weight), and by
  the ground: no two sites have room for the same things.
- **Trails a walker takes.** A piece with a `trail` lies where one leads within the way's `grade`:
  the cheapest dry way from the road, or from another piece's trail where it passes one (a fork),
  winding as the going is hard or soft, and rounded as a foot rounds it. How far every place is from
  the road by such a way is found once per road, so a place no trail reaches is never asked.
- **Deterministic.** Players collide with what is placed: the same scene, book and seed give the same
  bits on every machine (`integra_terrain::num`'s math, no hash maps, no threads; a test holds the
  fingerprint). Every beat, piece, part and thing draws from a stream of its own, by name, and pieces
  win beats in an exponential race: one more piece in a book moves only the beats it wins and what
  has to make room for it.
- **Refused as it is read.** `Book::from_json` says what and where: a thing whose size is not given,
  a trail of no known way, a band out of order, a part laid outside its piece or beside a later one, a
  landmark that need not be seen, a tale with fewer landmarks, waysides, hidden or natural places than
  the longest road wants of it.

## How a game stands it

Things are names in the game's words; the book says only their size. `compose` runs between shaping
the land and scattering its props, once the game has chosen the ground it needs for itself:

```rust
let growth = land.scatter(&reserved);                     // where the woods are
let what = compose(&Scene { land: &land, growth: &growth, road: &road, width, reserved: &reserved, words: &words }, &book, seed);
let mut kept = Grid::new(frame.nx, frame.nz, false);      // or `clearings()`, as discs
what.mark(frame, &mut kept);
let mut props = land.scatter_avoiding(&reserved, &kept);  // the same scatter, but for the ground kept clear
what.open(&mut props);                                    // and for what stands between the road and a landmark
```

| A thing is | Stood by | From a `Thing` |
|---|---|---|
| a scatter prop (a stone, a stump, a lantern) | `Props::plant(recipe, layer, [[x, y, z, scale, turn]])` | `[at[0], at[1], at[2], scale, turn]`: any way it faces |
| a settlement's building or furnishing | a landmark's `Place::Spot`, or `Furnish::spots` | `Spot { at: [at[0], at[2]], facing: quarter(), size: its body's width and depth }`, `loose` where it is set down without a foundation (a cart, a gate over a trail) |
| a kit of the game's own | the game | its foot at `at`, turned `turn` of a full turn about +Y (+Z at 0, +X at a quarter) |

- **What a settlement builds is `square`** in the book. Buildings stand on the quarters of the
  compass only, so a piece with something square in it is laid out whole on them, at the quarter its
  site faces best (and a site it must be turned far for is worth less): `quarter()` is then exact, and
  nothing beside the building is moved out of place by rounding.
- **A trail is a settlement's `Route`** (`road` its `way`, `through` its points: from the road's middle,
  or from the trail it forks from, to before the piece's first part) or a strip the game paints. A
  settlement smooths, grades and levels as it builds, so plan it on the land first and read the
  ground's height again for what stands beside it.
- **`at` is the lowest ground under a thing**, so no side of it hangs in the air; on a slope its other
  side is let into the ground, by a quarter of its height at most (`Body::sinks` where that is too much:
  what people set down, they set down level).

## Seeing one

`integra terrain RECIPE --setpieces BOOK --map map.png --view view.png` composes along the path of the
recipe's course, between its outermost landings, every landing kept clear. The map rings each piece in
its beat's colour (landmarks red, waysides yellow, hidden places violet, nature's green), numbered in
the order of the road, with its things and trail; the view stands each thing as a block of its size,
its front pale, and names what is near when seen from the ground (`--camera ground --at X,Z`). The report
gives each place its reasons and each piece left out what stopped it. `--words wood,stone` says what
is said of the road (`Tale::on`).

The engine's own book, for its tests and for looking at the composer, is
`crates/setpieces/tests/book.json`, and its valley `valley.json` beside it.

## What it costs

With the test book's sixteen pieces, 24 roads of 206 to 606 m cost 2.9 to 7.6 ms each (5.1 on average,
where one scatter of the same lands takes 5.0); with twice the pieces 8.2 on average and 12.0 at most.
Processor time, the least of sixty runs, dev profile, on a busy machine (a load of 35 on 24 threads).

The land is read once into a 4 m grid (heights, the nearest of the road, crowns, water), each feature
and each kind of way over it once and only if some piece asks, each piece's sites once for all its
beats. The rest looks at a few hundred spots closely, and lays out some twenty pieces to stand a
dozen.

## What it does not do

- Nothing is stacked, leant or tilted, and no ground is levelled: a thing too large for its slope is
  not placed. What needs a floor cut for it is a settlement's building.
- It knows one road. Junctions, and roads that pass each other, are composed one at a time, the
  first's places `reserved` to the second.
- Sight knows the land and its woods, not the other pieces: a tower is not hidden by the gate before it.
