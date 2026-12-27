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
duel.look_round(dt, &spec, &me, Some(&foe), &space);         // among walls: your `Surroundings`, or not at all
duel.update(dt, &spec, &Picture::whole(aspect), &me, Some(&foe), &keeps, View::Steered);
let open_air = rest.toward(&duel.camera(figure_centre, duel.look().aim()), duel.engaged());
let placed = rig.update(dt, &space, figure_centre, Vec3::UP, (open_air.eye, open_air.target), &lens);
duel.fitted((open_air.eye - open_air.target).length(), (placed.eye - placed.target).length());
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
- **A foe far off is seen through a longer lens** (`lens`, `lens_at`, `lens_pace`): out of reach the view
  closes in on it, no narrower than the first of `lens` and no further than puts the foe the second of
  it tall in the picture, and the boom is drawn back meanwhile so that the follower does not grow. It has
  a slow pace of its own, so a foe leaping off and back swings no view; what is about to leave the picture
  opens it twice as quickly as it closes in.
- **A foe that runs under the follower's leap** is composed where its head will be a moment on, as the
  follower's is, and while it is beside or behind the lens the boom is drawn back if that shows it again.
- **Whose view it is** (`View`). `Steered`: the duel turns it. `Aimed`: the duel turns it just where
  it is told, quicker, for a crosshair that must lie on the foe. `Held`: the player's own; only the
  eye, the boom and the view angle are composed, for the way they look. A player's look aside of a
  steered view is the game's to add: `Duel::camera` takes any aim, and all of them go through one
  look point, so the crosshair's ray, a shot and the picture agree.
- **How it moves** (`Pace`): each value has a speed, gains and loses it at a bounded rate, brakes in
  time and does not pass a goal that stands. A moving foe is followed at its own speed. Right over
  the follower (`close`) the turn holds; a foe that leapt over is then turned to one way round. A
  beast standing astride the follower is turned to by its head, wherever its body is.
- **A foe that snarls and swings its head leaves the boom about where it is**: only a quick move of that head (it
  rears up, it runs past) is looked ahead for, and the boom comes in half as quickly as it draws back.
- **It never stands in the foe**: the eye rises over it, or comes in before one too tall for that.
- **It steps aside of what is behind the follower** (`look_round`, `aside`): see below.

## In tight places

What `Duel` places is an open-air camera; the crate's `Rig` fits it among walls as it does any: its look
point may be under the figure's middle, and with nothing in the way its boom is followed as it is, however
fast it draws in and out. But the boom of a fight is short, and a follower that dodges back at the camera
beside a pillar left it none: the picture was its back, or not it at all. Four things keep it in:

- **`Duel::look_round(dt, &spec, &me, foe, &space)`**, before each `update`, asks the rig's own
  `Surroundings` after six places to stand: `side` and two further out, up to `aside`, over either shoulder.
  Each costs what it loses of the boom, what stands right before the lens there on the way to the foe,
  and a little for being further out or over the other shoulder; the worse of now and of where the follower
  will be in 0.3 s, so the eye is over before the follower has backed into what is behind it. The eye slides
  there at `slide`; the view turns only as far as keeps the foe where it was. Once the usual place has been
  good for a third of a second it goes back. In the open one place is asked after, every third frame.
- **The rig predicts the figure only as far as it can go.** It draws the boom in ahead of what will be in
  the way; it no longer runs the figure on through the pillar it is about to stop at, where its head would
  be hidden.
- **Its boom cut short all the same, the rig brings the look point back towards the figure**, as far as
  keeps the figure within three quarters of the way to the picture's side, unless that is behind what cut
  the boom short.
- **`Duel::fitted(wanted, had)`**, after the rig: how long the boom was and what it left of it. The next
  picture is composed for the boom there is: the view opens, and looks up at a rearing beast that so short
  a boom would cut off at the neck, and the longer lens gives way, which would show nothing but the
  follower's back.

Lengths are in the follower's own heights, so the defaults hold for any scale: the tests compose a
foe from half the follower's height to ten times it.

Cost: about 1.5 µs a frame, nothing allocated, and what the world's own sweeps take. `look_round` asks after one
place in the open (five or six queries; every third frame while the follower stands or walks), all six the frame
the usual one is first wanting, and three a frame until it is back there: over a recorded boss fight in a walled
level 0.14 to 0.19 ms a frame on a busy machine, beside the 0.5 to 0.7 ms of the rig itself.
`examples/duel_track.rs` runs a `Spec` over a recorded fight's positions, among posts if given some, and prints
how it is filmed (the foe's share, whose head is in the picture, how far the pitch goes, how suddenly anything
turns) in a second, for tuning without playing.
