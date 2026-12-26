# Duel camera

`integra_camera::duel`: two bodies composed in one picture while they fight, whatever either of them jumps over.

A camera that follows a body, or looks at a foe, films a fight badly: it looks down at the floor
when the two are close, climbs over the follower's head when it jumps, leaves a small foe small and
cuts off a tall one's head. `Duel` answers each frame, from a `Follower`, the `Foe` it fights
(its real extents, and where its head is), whatever else must be seen (`Keep`: a second foe, where a
leap will land) and the part of the picture the interface leaves (`Picture`), where the eye, the look
point, the pitch and the view angle should be, eased.

```rust
let (spec, mut duel) = (Spec::default(), Duel::default());
duel.begin(look);                                             // a target lock begins from here
// each frame:
duel.update(dt, &spec, &Picture::whole(aspect), &me, Some(&foe), &keeps, View::Steered);
let open_air = rest.toward(&duel.camera(figure_centre, duel.look().aim()), duel.engaged());
```

- **What it composes.** The foe's face is on a line in the upper third (`face`), as far as the
  crosshair stays on its body (`body`); the follower low and to one side (`side`, `past`); both
  heads inside the free part of the picture (`keep`); the pitch inside `pitch`, so the horizon stays
  in it.
- **The pitch is the foe's, the eye's height the follower's.** The eye's height is taken from the
  floor the follower stands on, not from the follower: a jump raises the body in the picture and takes
  the eye only part of the way (`follow`, `trail`), further only as far as the body would leave the
  picture. So the camera never looks down on a head because that head jumped, and coming down it
  brakes in time for the height it will stand at (`Moving::land`): a landing does not dip it. It is
  composed where a leap will have the follower a moment on, so it does not trail one. Only a foe on
  lower ground than that floor is looked down at steeply (`below`, `deep`); one the follower has leapt
  high over, somewhat (`aloft`).
- **The boom comes in as the foe does** (`back`, `reach`), and is drawn back, with the view opened,
  by the least that keeps everything in: a bisection over a handful of sight lines.
- **Whose view it is** (`View`). `Steered`: the duel turns it. `Aimed`: the duel turns it just where
  it is told, quicker, for a crosshair that must lie on the foe. `Held`: the player's own; only the
  eye, the boom and the view angle are composed, for the way they look. A player's look aside of a
  steered view is the game's to add: `Duel::camera` takes any aim, and all of them go through one
  look point, so the crosshair's ray, a shot and the picture agree.
- **How it moves** (`Pace`): each value has a speed, gains and loses it at a bounded rate, brakes in
  time and does not pass a goal that stands. A moving foe is followed at its own speed. Right over
  the follower (`close`) the turn holds; a foe that leapt over is then turned to one way round. A
  beast standing astride the follower is turned to by its head, wherever its body is.
- **It never stands in the foe**: the eye rises over it, or comes in before one too tall for that.

Lengths are in the follower's own heights, so the defaults hold for any scale: the tests compose a
foe from half the follower's height to ten times it. What it places is an open-air camera; the
crate's `Rig` fits it among walls as it does any: its look point may be under the figure's middle, and
with nothing in the way its boom is followed as it is, however fast it draws in and out.

Cost: about 1 µs a frame, nothing allocated. `examples/duel_track.rs` runs a `Spec` over a recorded
fight's positions and prints how it is filmed (the foe's share, whose head is in the picture, how
far the pitch goes, how suddenly anything turns) in a second, for tuning without playing.
