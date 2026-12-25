# Polish: the camera

Write-up of the camera's part of the 2026-12-24 polish: `integra_camera` (Rust) and `ig.camera`
(Blood), the same bits in both, and the ground a game's camera asks about.

## What was wrong

A figure walking or running lost its place in the picture for a frame or a few where the boom was cut
short all at once, in the game's own test of walking in through a town's doorways:

- **A wall's top behind a figure looking up, a wall that hides only its head looking level or down.**
  The boom came in the frame it met it, the look point (a metre and more over the figure) only eased
  down from then on, and the chest was out of the foot of the picture meanwhile: 58 frames of
  150 walks. The look point was held down only looking up, and only where the figure already was.
- **A gate's post swinging across the boom.** The boom shortened by up to 2.06 m in a tenth of a
  second (the test allows 1.5): one look 0.15 s ahead is less than closing in smoothly takes, and what
  the look ahead asked about was seen from the figure's head *now*, not from where it would be.
- **Between a wall and the edge of a chest** (a wide lens, no room for the boom), the picture's near
  plane cut the wall: the eye was pushed straight off what was near it once, along the axes only, so
  an edge that stands diagonally from it was not felt, and off the wall was into the chest.

## What it does now

- The look point is held as low as keeps the chest in the picture at every pitch, where the figure is
  and where it will be `CEILING_AHEAD` on; its floor each frame is the closed form of the same rule
  (`highest_look`: the height is linear in it), and if the boom is cut without warning the look point
  comes down the same frame. Not on a wall looked down along, where the figure lies across the picture.
- The boom is asked for 0.15, 0.25, 0.35 and 0.5 s ahead, the head moved with the figure, and what
  waits at a later moment may still be longer now by 8 m/s until then (a velocity-bounded approach to
  a predicted obstacle, in place of one probe). Tuned on the game's walks over 24 settings.
- The eye stands off by projecting out of the deepest contact in turn (Gauss-Seidel, as position-based
  solvers do) over the faces, edges and corners of the cube its clearance makes.

| 150 walks in through doorways | before | now |
|---|---|---|
| frames without the figure in the picture | 58 | **0** |
| the most the boom shortens in 0.1 s | 2.06 m | **1.42 m** |

## What it costs

`Rig::update` on those walks (16,500 frames in the wood valley's town, dev profile, Core Ultra 9 275HX, a
shared machine; medians of five rounds):

| | µs a frame |
|---|---|
| before | 105 |
| with the longer look ahead | 187 |
| and the ground's rays skipped where the boom is plainly over it | **27** |

Nearly all of it was the game's ground: each sweep marched nine rays over the heightfield. The land's
block tops (`integra_terrain::tops`, `Tops::clears`, public for it) say in one look that nothing within
the ball's way reaches the ground, and only the rest is marched. Every camera of the walks is the same
to the bit with and without it.

Every camera placed among walls differs from before; one in the open does not. Goldens of `rigs` and
`asides` regenerated from the Rust; `figures` unchanged.
