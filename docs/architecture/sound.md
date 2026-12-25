# Sound

Audio as presentation: the director, the mixer and the browser's audio thread, split where the threads are.

Audio is presentation, like the renderer: it reads the world as drawn and never feeds back into
the rules, so nothing in it needs determinism. It is split where the threads are:

```text
 game client (page's thread)                              │  audio thread (AudioWorklet)
 the game's sound module: what changed, what lasts        │  crates/web/src/speaker.js (integra_web::speaker)
   → integra_audio::Audio (the director)                  │    → integra_audio::Mixer
       hear · rank · virtualize · ways · space            │        voices → buses → reverb
       → command words, one postMessage a frame ──────────┼─►      → world filter → look-ahead limiter
 integra_audio::synth: recipes → PCM, while loading ──────┼─►  samples, moved once
 integra_audio::wav: recordings (embedded WAV) → PCM ─────┘
```

- **Sounds as data.** A game's sound data holds the buses, the sounds (which recipe
  and variants, or which recordings; bus, volume and variation, how they spread, priority,
  limits) and the recipes they are made from, and *events*: the names the client fires
  (`step.grass`, `shot.flame.fly`, `burst.explosion`), each naming its sound, several (one drawn
  at random) or *layers*: every layer one more sound started with the event, with its own delay,
  volume, pitch range and chance, a near layer fading out or a far one fading in with the
  listener's distance (`within`, `beyond`), and for the listener's own moments only or everyone
  else's (`who`, against the emit's `mine`). A sound may mark its `peak` (where its transient
  lands): `play_event_toward` places every layer so its peak meets a moment still to come (a
  swing meeting the blow), starting into the sound when that moment is too close. The client
  fires events and holds loops; what they sound like is the data's. An event is had by number
  (`EventId`, kept for the bank's life: one taken out and added again is the same event), by its
  name, or by a **chain** of names tried most particular first (`Bank::resolve(Chain)`: a shot's
  flight its skill's own, else its shooter's kind's, else its element's), the chain's parts
  borrowed and joined by the bank, worked out once and kept until an event is added or taken
  out, so a frame builds no names as text; an event of no layers stops a chain (silent on
  purpose), and a name the game is still waiting for (a file of events not added yet) makes the
  chain wait rather than play a plainer one (`Resolved::Pending`). One that cannot start yet (its
  samples not loaded, its cooldown holding it) may be played *within* a while
  (`play_event_within`): the director tries it again each frame until it starts or is too late.
  A sample is a **recording**:
  real sound edited from CC0 sources, 16-bit WAV (sources listed beside them), compiled into the game and decoded at load (`integra_audio::wav::decode`), played
  at its own rate. The engine can also synthesize a sample from a recipe while the client loads,
  one per load step, at the speakers' own rate (Shinobi Society keeps only a few recipes, as a
  legacy that reads as a toy next to its recordings, replaced as each sound is reworked).
- **The director decides, the mixer only mixes.** Each frame the director hears every voice from
  the listener (`spatial::hear`: distance, both ears' gain, delay and highs, the low-pass of
  what is far or behind something, Doppler, the way it comes) and ranks the audible by priority and loudness: the first `voices` (40) are mixed,
  the rest are *virtual*, their place in their sound kept, and come back fading in where they
  would be. Loud sounds duck other buses by an envelope of their own (attack, hold, release,
  from when they are first heard, as deep as they are loud; the deepest wins on each bus), and
  a *muffle* closes the world's filter for a moment over what the game sets it to. What changed
  is written as command words; a frame with nothing new sends nothing.
- **The mixer is its own module, on its own thread.** The browser's `AudioWorkletProcessor`
  (`integra_web::speaker`: the engine's worklet script made a blob, the context opened by the
  page's first press and suspended while the tab is hidden or the sound muted) instantiates
  `integra-audio` built with `worklet` (an 82 KB module, no imports, no glue) and renders
  128-frame blocks there, so a frame the page spends generating a map never breaks the sound. It allocates nothing while rendering; every parameter glides block by block so
  nothing clicks. Its limiter looks a few milliseconds ahead (the mix comes out that much late),
  so a blast is turned down smoothly before it lands instead of pumping everything at it. Natively (a game's `integra play --audio`) the same mixer runs in-process and writes
  what it renders to a WAV file.
- **Two ears, a head between them.** A voice to one side reaches the far ear later (by up to
  0.66 ms) and duller: each ear has a shelf of one pole and one zero at `spatial::HEAD_HZ`
  (Brown and Duda, *A structural model for binaural sound synthesis*, 1998), the near ear's
  highs raised and the far one's lowered as the voice comes round to the side, while the lows,
  which go round a head, differ by the slight `PAN_WIDTH` alone. On average it is within 1.5 dB
  of a rigid sphere (Duda and Martens, 1998) at either ear from 125 Hz to 8 kHz
  (`tests/hearing.rs`), it costs a voice one state an ear, and on speakers it is still a pan.
  No measured head (HRTF) is used: a convolution an ear for each voice costs many times as
  much, for cues of height and of front and back that a head not the listener's own gives
  poorly. The muffle of a wall or of distance comes before both ears and the reverb, so what is
  behind a wall echoes dull as well.
- **The reverb is dense from the start.** What the voices send is smeared by four all-pass
  diffusers in a row (Dattorro, *Effect design*, 1997) before the eight lines of a feedback delay
  network mixed by a Householder matrix (Jot and Chaigne, 1991), so a blast in a hall is a wash
  within a tenth of a second (echo density after Abel and Huang, 2006, held by a test) instead of
  separate slaps.
- **A sound takes a way** (`integra_audio::ways`). What stands between a voice and the listener
  is not one number: the director asks for each voice's *way* (`Way`, `Copy`: how much it takes
  away, the point the sound seems to come from, how many metres longer it is than the straight
  line), and `spatial::hear` pans by the way's direction and fades, delays and dulls by its
  length. Straight and clear, it is the sound's own place. Blocked, three lines past the obstacle
  (left, right and over the listener) each give back part of the wall's muffle where they get by,
  so a trunk or the end of a wall muffles a little and nothing steps at its edge. Still blocked,
  ways round are weighed: through an **opening the game knows** (a doorway, a stairwell, a
  window opened, a hole a blast left: each its hole and the room it opens into; one corner, or
  two from the listener's room to the sound's) and round the **edges a ring of rays** finds round
  the listener (and rings round each edge: what no plan knows, a cave, dug ground, a hillside),
  each by how loud and clear it would arrive (every corner dulls it, more as the way bends there)
  against going through the wall; the strongest whose legs are clear is the way, and the sound is
  heard from its first corner, as far away as the whole way. The way heard before counts a little
  stronger (`Hearing::keep`), so two about equal do not flutter, and a voice eases to a new way:
  its muffle and length glide, and its direction turns at most `ways::TURN` (6 radians a second),
  so passing a corner at a run never jumps. A sound that travels and is first heard round a
  corner arrives as late as its way is long. How much walls, edges and corners take is the
  game's data (`Library::hearing`).
- **Generic in form.** The engine knows buses, sounds, events, listeners, emitters, spaces and
  ways; footsteps, skills and monsters are the game's events. The game supplies its world through
  one trait (`Surroundings`): whether a straight line is clear (the world's solids and the land),
  how far a ray goes (the director's own probe, which turns the space around the listener into
  the reverb and says how open it is, and the ring), and the openings it knows exactly
  (Shinobi Society's from its town's plan: `shinobi_society_presentation::hearing`).
- **Its cost is held.** `cargo bench -p integra-audio --bench mix` mixes 48 moving voices in space
  with the reverb and the world filter (about 2.5% of one core natively, about 4% as WebAssembly in
  V8) and runs the director over 300 voices (0.04 to 0.06 ms a frame), and over 300 voices in a
  roofed street of walls and doorways, finding their ways round (0.05 ms a frame), and fails over
  its budgets. The ways keep to the director's budget: a few voices asked a frame
  (`occlusion_every`, `occlusion_per_frame`), only those loud enough to matter (`worth`), a
  budget of line tests a frame (`occlusion_lines`, 24) and at most `ways::SEARCH` (8) for one
  voice, openings asked for again only as the listener moves, the ring's rays spread over frames
  (`ring_rays`, 4) and cast only while a voice worth it is lost behind something no opening
  leads round, the space is not open (the probe) and the listener is in no room a plan knows; out
  in the open nothing is searched, and nothing is allocated a frame. The
  competitors' audio (Web Audio nodes in three.js and PlayCanvas, Bevy's rodio) cannot run in the
  `bench/` arenas (no audio device, no Web Audio in Node), so audio has budgets, not guards.
