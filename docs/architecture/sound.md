# Sound

Audio as presentation: the director, the mixer and the browser's audio thread, split where the threads are.

Audio is presentation, like the renderer: it reads the world as drawn and never feeds back into
the rules, so nothing in it needs determinism. It is split where the threads are:

```text
 game client (page's thread)                              │  audio thread (AudioWorklet)
 games/shinobi-society/web/src/audio/sound.rs: what changed, what lasts        │  crates/web/src/speaker.js (integra_web::speaker)
   → integra_audio::Audio (the director)                  │    → integra_audio::Mixer
       hear · rank · virtualize · occlusion · space       │        voices → buses → reverb
       → command words, one postMessage a frame ──────────┼─►      → world filter → look-ahead limiter
 integra_audio::synth: recipes → PCM, while loading ──────┼─►  samples, moved once
 integra_audio::wav: recordings (embedded WAV) → PCM ─────┘
```

- **Sounds as data.** `games/shinobi-society/data/sounds/` holds the buses, the sounds (which recipe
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
  real sound edited from CC0 sources, 16-bit WAV under `sounds/recordings/` (sources listed
  beside them), compiled into the game and decoded at load (`integra_audio::wav::decode`), played
  at its own rate. The engine can also synthesize a sample from a recipe while the client loads,
  one per load step, at the speakers' own rate; the game's remaining recipes are a legacy that
  reads as a toy next to its recordings, replaced as each sound is reworked
  (the game's own *Sound* page).
- **The director decides, the mixer only mixes.** Each frame the director hears every voice from
  the listener (`spatial::hear`: distance, both ears' gain, delay and low-pass, Doppler,
  occlusion) and ranks the audible by priority and loudness: the first `voices` (40) are mixed,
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
  so a blast is turned down smoothly before it lands instead of pumping everything at it. Natively (`integra play --audio`) the same mixer runs in-process and writes
  what it renders to a WAV file.
- **Generic in form.** The engine knows buses, sounds, events, listeners, emitters and spaces;
  footsteps, jutsu and monsters are the game's events. The game supplies geometry through two
  closures: how occluded a line is (the world's solids and the land's heightfield) and how far a
  ray goes (the probe that turns the space around the listener into the reverb).
- **Its cost is held.** `cargo bench -p integra-audio --bench mix` mixes 48 moving voices in space
  with the reverb and the world filter (about 2.5% of one core natively, about 4% as WebAssembly in
  V8) and runs the director over 300 voices (0.06 ms a frame), and fails over its budgets. The
  competitors' audio (Web Audio nodes in three.js and PlayCanvas, Bevy's rodio) cannot run in the
  `bench/` arenas (no audio device, no Web Audio in Node), so audio has budgets, not guards.
