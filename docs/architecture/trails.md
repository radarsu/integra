# Trails

What a blade leaves in the air it cuts, drawn from the two ends of the blade each frame and a small spec kept as data.

```text
each frame:  hilt, tip, carrier, cut ─► Trails.blade(key, spec, ..)   a ring for each blade: poses, their times, how much of the cut shows
             an arc given whole      ─► Trails.arc(spec, ..)          a spinning blade's ring, a front of wind
             the camera              ─► Trails.build                  resampled along circle splines; held to its share of the picture
                                     ─► TrailFrame ─► Vfx.trails      cross sections (64 bytes each) and looks

renderer:    TrailBuffers.prepare   culled, sorted with every other soft sprite (soft_order.blood)
             trails.wgsl             body and edge, HDR, depth tested, before the temporal resolve
             trails_distort.wgsl     the body's push on what is behind it (High, Settings.distortion)
```

A game does this:

```blood
let trails = Trails.default()                             // kept between frames
trails.begin(seconds)                                     // each frame
trails.blade(id, spec, TrailBlade { hilt, tip, carrier: body, cut: 1.0 })
let frame = Frame { vfx: Vfx { trails: trails.build(camera, aspect), ..vfx }, ..frame }
```

`TrailSpec.default()` is a steel sword. Hand every blade over every frame it is held, `cut: 0.0`
while it is only carried, so the first frame of a swing knows where it came from.

- **Curves, at any frame rate.** A pose comes once a frame, and a fast blade turns 40° between two
  of them. Each end's path is a circle spline: a stretch between two poses is the arc of the circle
  through its neighbours, going over from the one before it to the one after. A swing is a turn
  about a hand or a body, so it is drawn on the circle it ran along: within 4 mm at 1.5 m out, with
  38° or 72° between poses (`trails.tests`). Cross sections are laid by the angle swept (5°), so a
  slow stretch costs two and a fast one as many as it needs.
- **No wedge.** Past 0.1 s between two frames, 150° of turn in one, or a carrier that jumped, the
  path between is not known: the trail ends there and another starts.
- **Time and speed.** A cross section's age is a share of the spec's `life`, and the tail is cut at
  the moment it dies, not at a pose, so 30 and 240 frames a second show the same stretch. How much
  shows goes by the tip's speed against its carrier (`speed`: where it starts to, where it is
  whole), pose by pose. A blade held at contact therefore lets its trail die at once, and what it
  struck is seen; where it goes on, the trail starts there.
- **The body** is streaks: noise long along the arc and fine across it, laid by how far the edge has
  run, so each stays where the blade left it, worn through from its thinnest parts as it ages
  (`erosion`). It is lit as a haze is (sky, sun and lamps through their shadows), never brighter
  than a white surface would be there. What is finer than a pixel fades to its mean.
- **The edge** is a line that always faces the eye, `width` metres wide, widest a little behind the
  blade and a hair where it dies; under a pixel wide it is drawn a pixel wide and dimmer. It takes
  light where it runs across the way between the light and the eye, as steel does (`shine`), and
  gives off its own (`glow`).
- **Never the picture.** `build` sums the share of the picture the body covers. Past the spec's
  `screen` the body draws in towards its edge, down to 0.3 of its width, and past that thins. It
  also thins seen along its own plane, and within 1.8 m of the eye.
- **Bending** (`distortion`, metres) adds the body's thickness, a lens running out to nothing on
  every side, to the distortion pass's pushes (`soft_targets.blood`). The first distortion in a frame
  costs that pass; without `Settings.distortion` or below `High` it is left out and nothing else
  changes.
- **Arcs.** `TrailArc` is a trail given whole for a frame, with its ages at its head and tail, for
  what has no blade to follow. `ends` brings both ends up from nothing, for a front of wind.

`Trails` allocates nothing once it has held the most blades it will. At most 64 trails are drawn a
frame. The regression pictures are `blood/render/effects/trails_drawn_tests.blood` (`INTEGRA_TRAIL_IMAGES=DIR` keeps them).

## Cost

Processor, a trail a frame, following the blade, laying its cross sections and summing its share of
the picture (32 of them, a blade turning 20 radians a second; `trails.tests.cost`): 4 µs, one
blade or sixteen. Four figures swinging at once are 16 µs, and 8 KB written to the GPU.

GPU, four cuts at once, mid-swing, by timestamps on a GeForce RTX 5080 Laptop through Dozen
(`regression.trails.cost`, medians of 128 frames with them less 128 without, taken in turn):

| Picture | Trails | Trails that bend what is behind them |
|---|---|---|
| 1280x720 | +0.11 ms | +0.16 ms |
| 1920x1080 | +0.23 ms | +0.35 ms |

A frame without a trail in view writes no buffer and draws nothing.
