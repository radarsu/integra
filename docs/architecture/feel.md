# Feel

`integra-feel`: how an impact lands on the player's senses, through camera trauma, kicks and the struck's reactions.

`integra-feel` is how an impact lands on the player's senses: the camera shaken by trauma
(Eiserloh's: impacts add it, it decays, the shake grows with its power over smooth noise per
channel) and jolted by kicks that spring back, bystanders' share by distance, the struck and
striking figures' animation slowed for a moment (a partial dip in their pace, never a freeze:
the world never stops), and per-impact *profiles* as data saying what the striker, the struck and
those near feel (pace dips, shake, kicks, body flashes, screen and edge pulses, body reactions,
sounds, muffling, hit markers) and how that escalates along a combo.

- **Presentation only.** The client drives it each frame from the impacts it sees; nothing in it
  feeds back into the rules, and it needs no determinism beyond repeating itself for one seed
  (plain `f32` with the standard library's functions). It allocates nothing per frame.
- **Aim is never shaken.** `CameraFeel::apply` returns the pose to draw with; the client keeps
  its unshaken camera for every ray it aims, picks or commands with, so a shot goes where the
  player aimed whatever the screen does. The player's screen-shake setting scales all camera
  motion and turns it off entirely.
- **Generic in form.** Roles are the striker, the struck and the near; sounds and splashes are
  names the game maps to its own audio events and effects. What a weapon or a technique feels
  like is the game's data.
