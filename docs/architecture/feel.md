# Feel

`ig.feel`: how an impact lands on the player's senses, through camera trauma, kicks and the struck's reactions.

`ig.feel` is how an impact lands on the player's senses: the camera shaken by trauma
(Eiserloh's: impacts add it, it decays, the shake grows with its power over smooth noise per
channel) and jolted by kicks that spring back, bystanders' share by distance, the struck and
striking figures' animation slowed for a moment (a partial dip in their pace, never a freeze:
the world never stops), and per-impact *profiles* as data saying what the striker, the struck and
those near feel (pace dips, shake, kicks, flashes on the body, screen and edge pulses, body reactions,
sounds, muffling, hit markers) and how that escalates along a combo.

- **Presentation only.** The client drives it each frame from the impacts it sees; nothing in it
  feeds back into the rules, and it needs no determinism beyond repeating itself for one seed
  (plain `f32` with the standard library's functions). It allocates nothing per frame.
- **Aim is never shaken.** `CameraFeel.apply` returns the pose to draw with; the client keeps
  its unshaken camera for every ray it aims, picks or commands with, so a shot goes where the
  player aimed whatever the screen does. The player's screen-shake setting scales all camera
  motion and turns it off entirely.
- **A blow lights the body where it lands** (`Flash`, `Flashes`; drawn by the renderer's `Hit`,
  `blood/render/light/balance.blood`): brightest at the contact, running a short way out over the side it came
  from, as far as the blow was hard, and gone. A figure keeps its last three. It is light on the
  figure's own surface (skin, cards and strands alike), measured against the scene's and levelling off
  short of white, so the hardest blow leaves a body, not a silhouette. A contact found on a coarser
  shape than the figure (a hit box) is brought onto its skin, and kept there as it moves, by
  `ig.physics.PosedBody` and `ig.physics.PosedBody`.
- **One budget for the screen** (`ScreenSpec.grant`): every source asks (blows' pulses, the edge
  glow, speed's lines, wash and streaming), the strongest shows and the rest give way, and the
  middle of the picture and the foe stay clear of anything wide.
- **Light that is not the scene's own** (`ig.render.Balance`): besides the blows', a rim and a
  soft key that set a figure off from its ground, in the colours and from the side of the scene's own
  key light, as far as the game says it stands out (`Accent.stands_out`); and a limit on what
  effects' lights (`PointLight`s) add together to the light a place holds, in stops, so none can
  bleach the picture. Lamps are the scene's own and are not held back. The defaults are for any
  game; one that wants others sets them (`Renderer.light.balance`).

  ```blood
  flashes.flash(struck, (at, push), profile.flash.scaled(resolved.scale))      // a blow lands
  flashes.update(dt)                                                           // every frame
  let on = flashes.on(struck)
  for i in 0..on.len() {
      if on[i] is .Some(f) { accent.hits[i] = Hit { at: f.at.0, push: f.at.1, reach: f.front(), amount: f.amount() } }
  }
  let shown = ScreenSpec {}.grant(asked, foe_on_screen, aspect)
  ```
- **Generic in form.** Roles are the striker, the struck and the near; sounds and splashes are
  names the game maps to its own audio events and effects. What a weapon or a technique feels
  like is the game's data.
