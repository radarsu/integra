# Weather

A weather over a whole map's sky, as a game builds it on the engine (the reactions table, the renderer's weather, deterministic hashes): a weather in the world, its kinds as files, and what it changes for rules and clients. Shinobi Society's is the example throughout.

In Shinobi Society a weather jutsu (a skill anyone may call) turns the whole map's sky
for most of a minute: a `Weather` in the world (who called it, which kind, when it began and how
long it lasts, the wind it blows, a seed, when it calls its next bolt), one at a time, everyone
sent it. A kind is named in world state by the stable id of its file's name (`Kind::def`, a
`DefId`), never by its place among the files, so adding a weather file leaves a stored world's
sky (and a bolt, a monster's act's sky, a weather jutsu) what it was. Each kind is a file of the
game's weather data (how far anyone sees under it, its wind and how hard bodies feel it, how it rises and
dies away, and what it does), and everything it does to the map goes through the elements' table:

```text
weather/<kind>.json ─► Kind ─► every tick, in the map's time, scaled by its strength (rising, dying away):
  falls ─► a stimulus on the top of whatever is at spots drawn over the whole map (the lowest of a few: hollows)
  soak  ─► a stimulus on every reactor out in it (nothing over its head: not under a roof)
  cells ─► a stimulus on field cells holding some materials, by chance (rain on fires; a gale's flame downwind)
  drift ─► clouds moved downwind a cell at a time (breaking up on other levels, off the map's edge)
  strikes ─► a Strike (its ring shown) ─► lands warning_ticks later: stimuli, harm, knock, a BOLT burst
sight · winds ─► views and monsters see no further; controls steer towards the wind's share in the air
```

- **Surfaces appear and disappear, sparsely.** A weather never covers the map cell by cell (a 192 m
  map is 150k cells, megabytes a state): it scatters patches (puddles, drifts, fog banks) a few
  times a second over all of it and lets their materials' own lives end them, and works on what is
  already there by chance per cell, so what it leaves is a few thousand cells at most; falls stop
  while the field holds as many chunks as the game's budget allows. How the whole map *looks* wet or white is drawn
  (the renderer's `Weather`), not simulated.
- **Deterministic like the field.** Spots, chances and strikes are hashes of the weather's seed, its
  age and a counter, never the world's generator, so clients predict the puddle under their feet
  and the wind on their own body exactly; someone else's weather starting is a `Game::disturbance`.
- **Counters are rules, not code.** What one weather left is the next one's to deal with through the
  table: rain washes snow into slush, snow freezes puddles and the wet, a gale dries puddles and
  blows fog away, a flame melts drifts and burns fog off, lightning runs through what rain left.
- **Time and persistence.** Its age is the map's time since it began, so it ages
  only on ticks the map moves (Izanagi's stillness holds it, and Izanagi brings it back as it
  was: [*Turning back time*](time.md)), and nothing of it is counted down: a tick that neither drifts its clouds nor calls a bolt
  writes nothing of it. The system is skipped while there is neither a sky nor a bolt. A stored
  place drops its weather and bolts when it loads.
- **A mechanism.** It can be switched off per level and compiled out (the `weather` feature);
  everything else reaches it through its module's functions alone ([*Mechanisms*](mechanisms.md)).
