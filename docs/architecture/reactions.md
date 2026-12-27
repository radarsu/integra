# Reactions as data

`integra-reactions`: surfaces, clouds and statuses that react with each other by one table of rules, so chain reactions emerge.

The environment is systemic: surfaces, clouds and the states bodies are in react with each other
by one table of rules, so chain reactions are never scripted. `integra-reactions` is the
mechanism; the game's table is a data file of its own (`rules.json`).

```text
rules.json ─► Rules ─spawn─► world: Settings (resource) · tables Stimulus · Material · Status · Rule (tick 0)
technique / prop / level ─► Application (stimulus, where, how far, who) ─► apply ─┬─► field cells: ground + air layers
                                                                                 └─► reactors' Statuses
every tick ─► step: decay (fire leaves smoke) ─► spread to neighbours ─► contact (what bodies stand in) ─► statuses tick
rules that emit ─► more applications, same tick (bounded) · rules that signal ─► the game (an explosion)
rules that flood ─► every connected cell of the material at once · a whole region (a lake) as one Flood
queries ─► influence (effects and tags on a body) · ground_at / air_at / blocks_line (smoke and sight)
```

- **Engine and game.** The engine knows stimuli, materials, statuses, tags and signals only by the
  names a rule file gives them, and *effects* only as numbers it combines (harm adds, `move_scale`
  and `traction` multiply). The game says what they mean: `elements` turns harm into damage
  (credited through the chain to whoever caused it), `stun` into a body that cannot act, traction
  into ice you slide on, `opaque` clouds into smoke that hides players from each other's views,
  and the `explode` signal into knockback. Dug ground raises `dust`, an opaque cloud like smoke
  that the blast which dug it does not blow away (a rule `on` dust before the blast's `anything`). The game also tells the field where its ground is
  and what it is made of (`Host`: blocks, generated land; lakes and ponds count as water, each its
  own region; the rest is the `bare` kind of ground its zone is made of, by the game's `grounds`
  table over the zone's main `material` (rock, soil, grass): rock, sand, grass, which rules may name and otherwise treat as nothing) and lists its reactors.
  The map's trees are reactors only while something could reach them: the game wakes one (an
  overlay edit with statuses) when a stimulus or a burning surface comes near, and lets it go
  again when nothing is left on it, so a forest costs nothing until it burns.
- **Contact asks for the ground only where it could be something.** What a body stands in is the
  surface a cell holds under it, else the ground's own base there, asked of the game for every
  half-metre cell under every reactor every tick: nearly always to hear of a meadow or a floor. A
  host says where its ground is *plain* for a whole rectangle (`Host::plain`: of no material or a
  bare one, in no region, at any height), exactly, from what it has at hand: the game from the
  land's samples under the rectangle (`Land::over`: no lake's sample among those a point of it
  reads, every zone they name of a bare kind or none), its pools (`Wet::reaches`) and its ponds;
  blocks and the town are of nothing wherever they stand. There contact reads the field alone,
  and a reactor over plain ground with no chunk of cells under it (`Field::holds`) is passed over
  whole. A stimulus reaching cells asks as little: a cell of plain ground is passed over when the
  stimulus has no rule for bare or empty ground, for empty air, or for what the cell holds
  (`Index::leaves`), so the walls of a burning hall, each passing its fire to every cell round it, cost
  nothing where there is only floor. Where the ground is not plain (a monster standing by a lake) the game remembers what it
  answered, point by point, while the terrain is the one it was asked of (the world's own outside
  its state: the blocks and the town as made, the map, the overlay's stamps,
  the ponds). And what a look through every cell would find (the soonest timer, the materials
  held, the cells holding anything) is worked out once for the chunks as read and kept with them
  until a cell is set, so decay, spreading and the game's waking of trees cost what the field
  holds, and nothing where no timer is up and no material held emits or touches. It is the same answer sooner, never another: the engine's tests step a field with a host
  that says so and one that says nothing and compare every tick's hash, and the game's ask every
  level's ground at every height wherever it is called plain
  (`matter::ground_the_elements_call_plain_is_bare_and_dry_wherever_it_is_asked`).
- **What a tick costs is what the field holds.** The chunks as read are kept with the world outside its
  state, in coordinate order in one list, each with a bit for every cell that holds something, and a tick
  reads again only the chunks that changed: a look through the field goes from bit to bit. The rule for a
  stimulus and what a layer holds is one read of a table made once from the rule file. A body in no
  status, or whose statuses are not due, costs a comparison. A field of any size and a line of sight of
  any length are safe to ask about: cells end some hundred thousand kilometres out, and a line to nowhere
  is no line.
- **Crashes are data too.** How a prop ends (smashed by an impact, burnt through, struck out of the
  air by a projectile) is one function in the game (`crash`) reading the prop kind's data; what it
  held, and what struck it, are applied as stimuli where it broke and on the ground below, so the
  table decides what they make together. The rules leave a `Burst` entity behind for a moment
  (what went off, where, how hard, with what): replicated, recorded and replayed like any state,
  read by no rule, it is how clients draw effects without guessing them from what changed.
- **A field over the ground.** Cells (0.5 m) in 8×8 chunks, one entity per chunk with anything in
  it: a ground material and a cloud, when each ends, the height of the surface they lie on (a
  puddle on a platform stays there) and who caused them. "When it ends" is a reading of the
  field's own `Clock` (on the world entity), which each step advances while anything is timed:
  time left is `until − clock`, exactly the steps before it decays whether a stimulus landed before
  or after the tick's step, and a rewind restores the clock with the field. Statuses are a
  fixed-size component on any entity that reacts.
- **Deterministic like the rules.** Cells are visited in coordinate order, spreading is decided
  from the field as it was before any of it, and chance is a hash of cell and tick, not the
  world's generator (which clients are never sent), so clients predict every flame. Fronts
  (`for_ticks`) stop a current bouncing between two cells forever; spreading never runs through
  base materials (fire creeping along oil does not creep across a meadow); `chain_limit`
  bounds any chain, `FLOOD_LIMIT` any flood.
- **Floods.** A rule that `flood`s acts at once on everything connected to where it matched that
  holds the same material: every cell of a puddle or a cloud, and a whole region of ground (a
  lake) as one `Flood`, a single small entity however large the lake, read in place of the
  ground's base by rules, contact and influence until it decays back into it. A bolt into a lake
  electrifies all of it, and the puddles on its shore, and stops at dry ground and ice.
- **Prediction.** What the elements do to your own movement is part of your world, so you predict
  it exactly; what someone else's element does to you (the puddle you stand in frozen under you)
  changes `Game::disturbance` (in Shinobi Society, every tick the environment changes how you
  move), so the correction counts as a hit, not a misprediction.
- **Drawn, not simulated.** A game's client turns the field into renderer effects
  (`integra_render::Effects`; Shinobi Society's, the example here): surfaces as patches draped over
  the ground with ragged outlines, fire, smoke, steam and current as procedurally shaded effect
  particles, up to eight point lights from what burns or crackles, a veil when the camera stands
  in a cloud, and grass burnt where the field burns. Everything is a function of the world and
  the clock (fading with each cell's time left), so nothing of it enters the simulation. What the
  field's cells are drawn as is kept from frame to frame:
  - It is worked out again when their chunks' stamp changes; only timers are re-read when nothing
    else did, and corners are kept until `Floor::key` under them changes.
  - Amounts are worked out again when the field's clock moves.
  - So a frame makes only its particles, and none out of the camera's sight (the
    engine's `ViewCone`) but their light.
  - Patch neighbourhoods and edges are the engine's (`integra_render::Surfaces`), and sparse grids
    are `integra_math::grid`.
  - The picture is bit for bit the one made afresh (a test of the game's holds it), at about a
    quarter of the CPU.
- **Bandwidth.** Surfaces travel in every snapshot like the rest of the environment (a chunk is
  ~1 KB). A cell's bytes change only when something happens to it (timers are clock readings,
  not counters), so in the byte deltas a lasting puddle or a hanging cloud costs nothing per tick
  but the clock's four bytes: a 30 m smoke cloud over a 20-bot village (Shinobi Society's
  bandwidth bench) went from 2643 to 1457 B per update (the village without it: 1337); its 11,304 cells still travel in each full state.
