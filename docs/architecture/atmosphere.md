# Atmosphere and time of day

How a frame's outdoor light is derived from the sun, the moon and a physical atmosphere rather than matched by hand.

Outdoors, a frame's light is derived, never hand-matched: a `Daytime` (where the sun and the
moon stand, `Bearing`s in degrees) and an `Atmosphere` (Rayleigh, aerosols, ozone, the ground
haze of `Fog.haze`, each relative to a clear Earth day) go through one physical model
(Hillaire 2020) to give everything else (`Lighting.outdoors`, `blood/render/light/atmosphere.blood`):

```text
Outdoors { time, atmosphere, clouds, fog, grade, puddles }
   ─► CPU model (small transmittance and multiple-scattering tables, cached per air; a haze shares the clear air's)
        ─► key light: sunlight through the air, or moonlight once the sun is down (the one shadow caster)
        ─► Sky { zenith, horizon, ground }: what Fallback's gradient sky draws
        ─► the ambient light's spherical harmonics (every tier; greyed as clouds cover the sky)
        ─► exposure adapted part of the way to the light; at night dim light graded cooler and greyer (`Grade.night`), bright light in its own colour
   ─► High: the same model on the GPU (air.blood, shaders/wgsl/air_luts.wgsl), between the shadow maps and the scene
        transmittance + multiple scattering   when the medium changes (its haze: one step in 8 frames)
        sky view                              when the sun, moon or eye height changes
        aerial perspective (frustum, to far)  every frame
        volume (froxels, to the shadow reach) every frame, when `Settings.volumetrics` is on
```

- **One model, two tiers.** `High` draws the sky from the sky view table, puts the aerial
  perspective table in front of every surface (`apply_fog`), and the volume (mist and near haze
  lit through the shadow map, the clouds' shadow and the local lights: light shafts, halos round
  lamps) in front of that; past the volume's reach the mist is analytic, lit alike. `Fallback`
  keeps its uniform-only gradient sky and analytic haze and mist, with colours the CPU model
  derives, so both tiers agree on the light. Without an `Air` (`Sky.air`: a studio, a portrait)
  the sky is the gradient on every tier.
- **Shafts are looked up finer than the grid is cut.** A froxel far off is metres deep, a post's shaft
  a hand's breadth: the key light's shadow is looked up at 128 places along each column
  (`SHAFT_LOOKUPS`) and averaged over its slices, once where a slice hides next to nothing. One
  lookup a slice left dark smudges hanging in the mist. Nothing leans on the frame before, so a
  shaft neither trails nor shimmers.
- **An imported sky.** `AirPasses.set_panorama` (`panorama.blood`) takes an equirectangular
  RGB9E5 panorama in linear light into the sky view's binding on `High` (other tiers refuse it):
  it is the sky and the sharp part of reflections, its diffuse light is projected once at upload
  into the same spherical harmonics, and the atmosphere's tables, aerial perspective and volume
  are skipped while it is installed; the key light and the clouds stay the frame's.
  `clear_sky_panorama` returns to the model.
- **The haze is local.** All of the ground haze lies between the eye and the land; the sky and the
  sunlight go through only a share of it (`HAZE_SKY_SHARE`), so near and far separate while the
  sky stays blue.
- **The weather acts on what it always did.** It greys `Sky.zenith` and `horizon` and dims the
  key light; on `High` the sky, its aerial perspective and the clouds' light are scaled by how far
  those were moved off the model's own.
- **A weather comes in without a spike.** Its haze, clouds, light and wind change on every frame it
  rises over, so nothing that is dear is done anew for them:
  - The CPU model moves with the haze in steps of 13 % (`haze_key`), and a step takes what the clear air's tables
    already hold (`atmosphere.blood` `Clear`): their optical depths, the haze's added, and the
    multiple scattering gathered again only where the haze lies. The ambient light under any clouds
    is a weighed sum of a few harmonics kept with the model (`SkyShBasis`), and so is what the
    probes' rays find of the sky.
  - The GPU's tables take a new haze at most every 8 frames (`HAZE_LUT_COOLDOWN`); the aerial
    perspective takes it on every frame.
  - The clouds are carried over while the weather thickens them, brightened or dimmed to its light; only a
    cut (the camera's, or a sky that jumps) marches them all.
  - What drifts is where its wind has taken it so far (`scene.carried`, `carried.blood`), never `wind * time`,
    which moves everything by hundreds of metres as soon as the wind changes.
  - A lightning flash is added over what is kept from frame to frame (the clouds, the environment
    map, the eye's adaptation), never into it. The temporal history holds the whole picture, so there
    the history is relit instead: on a frame lightning changed, by how the light round each pixel did,
    and at most as much as the lightning can have (`temporal.blood` `Seen.relit`).
- **Clouds.** On `High` they are lit by the sun or moon through the air at their own height (they
  glow after sunset on the ground), and the ambient light dims where their shadow falls.
- **A storm's deck.** `Clouds.storm` (`lighting.blood` `Storm`, `storm.blood`, `shaders/wgsl/storm.wgsl`)
  is a slab of dark cloud far under the sky's layer over one place, out to a reach and torn open
  from its middle: its underside a height field of rolls and billowed pouches a short march finds,
  lit as a share of the sky it hides, hanging lower and darker over its heart (where it was
  called), silvered by the key light where its rim and its tear are thin, and lit from within by up
  to four flashes of lightning; sheets of rain grey the sky under
  it. It is the weather's (a game sets it from its weather's data, as Shinobi Society's
  weathers do), drawn over the sky and its clouds on every tier (six march steps where the clouds
  are marched, four where they are flat, three where there are none; fewer in reflections), at full
  resolution every frame even where the clouds are carried over (it is low: carried over it would
  smear), and nothing behind it is marched where it hides the sky. Its lanes ride after the
  atmosphere's in the scene uniform (`air.uniform`).
- **Cost.** The table sizes, step counts and the volume's grids are constants of `air.blood` and
  `shaders/wgsl/air_luts.wgsl`; a quality preset picks the volume's rate (`Volumetrics`).
- **Exposure in two parts.** The time of day's adaptation is the absolute part (night reads
  darker than day, by `ADAPTATION`'s share); on `High` the lens's metering (`lens.blood`) corrects
  on top of it within its own small range.
- **A game's times.** A game names its times of day as data (Shinobi Society: a biome's `air`,
  `hero` and `dusk`); a day–night cycle is a `Daytime` moving.
