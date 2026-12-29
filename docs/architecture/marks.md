# Marks

`ig.render.GuideMesh`: what a game draws over its world to say something (where a blow will land, what a skill would reach, whose a place is), and how much of the picture all of it may take.

A mark tells a player something the scene cannot. Drawn carelessly it reads as a debug view laid over
the game: glowing vector rings, several at once, lying over props and bodies. So the engine draws a mark
as something lying in the world, and holds how many there are and how much of the picture they cover.
A game says what each one means; it does not tune any of this to get a clean picture.

The code is `integra/blood/render/effects/guides.blood` (the shapes), `blood/render/effects/strokes.blood` (how one lies on the
ground), `blood/render/effects/marks.blood` (how a frame's marks share the picture) and `shaders/wgsl/guides.wgsl` (how they
are drawn).

## A few lines get clean telegraphs

```blood
let mesh = GuideMesh.new(eye)
let harm = Tint { color: crimson, glow: 1.5, opacity: 1.0, stark: 1.0 }

// A slam landing in 0.4 s, of a second's windup, 5 m round `at`.
mesh.mark(Mark.harm(attack, 0.4)) { mut mesh =>
    mesh.disc(at, 5.0, ground, Ring { rim: 0.05, fill: 0.0, progress: 0.6 }, harm)
}
// What the player's own blow would reach: it says nothing worth reading while harm is on its way.
mesh.mark(Mark { meaning: .Own, yields: true }) { mut mesh =>
    mesh.sector(feet, forward, 3.0, 60.0, ground, Edge { width: 0.1 }, mine)
}

mesh.settle(MarkSpec {}, MarkView { eye, forward, fov_y, aspect })
renderer.draw(Frame { guides: mesh.guides(), ..frame })
```

`ground(x, z)` is the caller's: how high the ground is there, or `.None` over a hole.

## They lie on the ground

- **Every shape is one line along its outline**: `disc`, `sector`, `arc`, `strip`, `line`, `track`. Its
  inside is left alone. `Ring { rim, fill }` washes a disc's inside thinly when asked to.
- **It follows the ground**, up slopes and over steps, and breaks at a wall or a hole.
- **It passes under what stands there.** A game's ground often answers with the top of a plinth or a
  stone, as that is what a foot would stand on. A stroke that meets a sudden rise no wider than
  `BUMP` keeps to the ground either side of it (`Course.lay`), and the shader hides what lies behind or
  under any solid the prepass saw standing over the ground there (`standing`). So a lantern, a figure or
  a sword stands in front of a mark; only grass, which the prepass does not know, is drawn under it.
  Without a prepass the depth test alone does this, a foot's height less exactly.
- **It is a material.** A stroke of a brush: its edges wander, its paint lies in streaks drier towards
  its sides. It is lit by the sky, the sun or moon through its shadows, and the lamps round it. A
  **stark** one (`Tint.stark`, for what must be read at once) is scorched into the ground: char, and an
  ember running through it. Light between dark edges reads on ground of any colour and lightness.
- **What glows is seen as bright as it was asked to be** at whatever exposure the scene is drawn
  (`seen` in the shader), so a colour chosen by day is the same colour in a dim night.

## The clock

A stroke with a `progress` is a fuse. Until it is lit it smoulders: thin, broken, dim. The fire burns
along it and it stays alight behind it, its two fronts flaring as they run.

- A ring's fuse is lit on the side nearest the eye, and the fronts meet on its far side as it strikes.
- An open shape's (`sector`, `strip`, `arc`) runs from its two ends and meets in its middle.
- A `line`'s runs from its start to its end.

## They share the picture

`mark(Mark, draw)` says what the guides drawn within it mean and how soon; `settle` weighs the frame's
against each other, once, after all are drawn. `Meaning` puts them in order: `Harm` (a blow on its way),
`Threat` (one still being aimed), `Own`, `Other`, `Place`. What lies on the ground outside any mark is a
place's. Guides that lie on nothing (a lane through the air, a glyph) outside a mark are left as they are.

1. **One shape for one attack.** Of an attack's zones lying inside each other (`Mark.attack` the same),
   only the one to act on is drawn: the soonest, and of two landing together, the wider.
2. **The most urgent is drawn in full**, with any harm landing within `together` seconds of it. The rest
   is lighter (`quiet_weight`) and fainter (`quiet_opacity`), and what warns of nothing is never drawn at
   full weight.
3. **No more than `kinds` meanings at once**, the most pressing first. What `yields` gives way whole to
   any harm on its way.
4. **All of them stay under `share` of the picture**: past it, the least urgent are thinned, then left out.
5. **Every stroke has its weight on the picture**: between `thinnest` and `thickest` of its height, so a
   ring reads forty metres off and is no band across the screen at the player's feet.

`Mark.shown` (0 to 1) is how far a mark has come in: what gives way to it goes by as much, so nothing
pops. Every guide keeps its vertices where they were in the mesh; what is left out loses its triangles.

`MarkSpec` reads as JSON, with defaults for a camera over a shoulder. A game keeps its own as
data.

## Cost

The work is on the CPU, a few hundred short sections a ring, and nothing is allocated a frame: a mesh
takes up the buffers of the one before it. The pixels are fewer than a filled disc's by far, as only the
line is drawn. `a battlefield's frame of guides allocates nothing once warm` holds a crowded battlefield's.

## Checks

- `blood test blood/render/effects/strokes_tests.blood` and `marks_tests.blood` beside it: the strokes (under a plinth, over a step, broken at a
  wall; where the fuse closes) and the sharing (merging, kinds, the share held, the weight near and far).
- `a stark guide reads light on dark on pale ground and on dark`: a disc and a sector on sand,
  terracotta and moss, at noon, at night and in a studio, burning and still smouldering.
  `INTEGRA_FEEDBACK_IMAGES=<dir>` writes the pictures.
- `a ring on the ground passes behind what stands on it`: nothing of a ring on a stone's top or
  face.
- [What covers the picture](tags.md) counts a frame's marks by the feature that drew them.
