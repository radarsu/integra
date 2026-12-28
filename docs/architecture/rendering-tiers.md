# Rendering tiers

The renderer's feature levels (`Tier`), decided once from what the GPU adapter can do, and what each tier draws.

One renderer (`crates/render`), several feature levels. Which one a frame is drawn at is the
renderer's `Tier`, decided once from what the GPU adapter can do (never from the backend's name),
and everything written for a tier may use what it promises without checking again:

| Tier | Where | Promises |
|---|---|---|
| `High` | WebGPU in the browser; every native backend that meets WebGPU's baseline (Vulkan, Metal, DX12) | compute, storage buffers and textures, indirect draws, WebGPU's default limits |
| `Fallback` | WebGL2, and native OpenGL (wgpu's GL backend never reaches the baseline) | render passes and uniform buffers only, WebGL2's limits |
| `Ultra` (planned) | the native client only | what wgpu offers natively beyond WebGPU: hardware ray tracing, mesh shaders, bindless resources |

- **`High` is the target.** New rendering work (GPU culling, compute skinning, better ambient
  occlusion and lighting, temporal upscaling) is written for `High`; `Fallback` keeps today's
  render-pass-only frame and is kept working, not extended, so browsers without WebGPU still play.
  The first technique only `High` has is the lens (`crates/render/src/post.rs`): the eye's
  adaptation metered by a compute histogram, and the grade's look baked into a 3D table;
  `Fallback` draws the grade's own exposure and evaluates the same look per pixel.
  Compute skinning is `High`'s (`Settings::compute_skinning`, `crates/render/src/skinning.rs`):
  each model drawn is skinned once a frame and every pass reads it; `Fallback` skins in each
  vertex shader. The sky's marched clouds are `High`'s to carry between frames
  (`Settings::cloud_reuse`, `crates/render/src/clouds.rs`): marched at half resolution, a quarter
  of the pixels a frame on a 2×2 schedule, the rest reprojected by the camera's turn, and drawn by
  the sky; stills march every pixel. A storm's deck under them
  (`crates/render/src/storm.rs`) is drawn on every tier, at full resolution every frame.
  The atmosphere's tables and volumetric light ([*Atmosphere and time of day*](atmosphere.md)) are `High`'s too;
  `Fallback` draws the same light from the CPU model's colours.
  So is the tags image, tooling that says which tagged model or guide each pixel shows (`Settings::tags`, [*Tags and picture layers*](tags.md)).
  Temporal anti-aliasing and upscaling is `High`'s with float targets (`Settings::temporal`,
  `crates/render/src/temporal.rs`): the scene drawn at the render scale, one sample a pixel,
  moved within it every frame, and resolved at the output's size into a history reprojected by
  depth and the camera (and by the skinned models' own motion). Without it the picture is
  multisampled and upscaled spatially. On `Fallback`, multisampling stands in for it, at a
  render scale of 1 at least: its render scale is the resolve's, and a spatial upscale from that
  few pixels is far blurrier. Stills and insets never take it. Where it is weaker than
  multisampling:
  - Lines thinner than a pixel fade while the camera steps past them. Their locks hold them only
    where the camera's move takes them with the surface behind.
  - Fine texture softens in motion, as the history is read between its pixels every frame. Where the
    picture moves the resolve takes more of the frame itself (temporal.wgsl `MOVING_NEW`), which
    keeps nearly all of it; the sharpening (`Settings::sharpen`) gives some back.
  - What moves by itself without a skinned model's motion (wind sway, rigid and shattered
    pieces) is reprojected as if only the camera moved, so grass close by blurs in the wind.

  At 1080p on a laptop RTX 3080 the resolve costs 0.25 ms (0.44–0.59 at 1440p). A village frame
  at two thirds costs 3.6–4.5 ms, against 5.3–8.1 for 4× multisampling at the output's size.
- **Depth and distance.** Every tier draws with reversed depth in a 32-bit float buffer (the
  renderer's crate docs, *Depth*), so a far plane kilometres away keeps the near field precise;
  WebGL2, without clip control, gets a 24-bit buffer's precision from it, and pipelines name their
  depth test by what passes (nearer, farther), never by a comparison. Depth breaks no ties, so
  content keeps coplanar faces apart: a town is settled as it is dressed, so nothing it draws
  z-fights (`integra_settlement::draw::fights`, held by a test over every biome's town), and a kit's
  parts as it is built (`settle_mesh`, held by a test over every kit). How far things are drawn is
  the caller's: the sun's shadow reach is a setting (`Settings::shadow_distance`), and a frame's
  `Handover` is a band where near geometry dissolves, by an ordered dither, into stand-ins drawn
  for it from far off (a town's chunk proxies), so a client hands detail over without pops.
- **Occlusion is what is really shut.** Where float targets are (`Settings::ambient_occlusion`,
  occlusion.wgsl), each pixel of a half-resolution prepass looks along one slice of its hemisphere,
  eight samples to a side, and keeps the directions they shut as a mask of 32 bits (ground-truth
  ambient occlusion, Jimenez 2016, over the visibility bitmask of Therrien 2023): a sample shuts only
  what lies behind it for half the radius, so light passes behind a post or a rail and no dark
  line runs round what stands before a far wall. Four by four turns of the slice are averaged by one
  5×5 pass that keeps to the pixel's plane; nothing leans on a frame before.
  `ambient_occlusion_is_what_rays_over_the_hemisphere_see` holds it to rays traced through the same
  boxes. Contact shadows (`Settings::contact_shadows`, a march through the same depths towards the
  sun) are `High`'s, and go through the same blur.
- **A surface neither loses light nor makes any.** The lobes and what they send back in all are in
  brdf.wgsl, for the sun, the lamps and the sky alike: a rough metal gets back what bounces twice
  off its facets (Turquin 2019), and the matter under a dielectric only what its surface did not
  mirror (Fdez-Agüera 2019). A module that lights a surface by itself (mesh_directional.wgsl) says
  it the same way: `directional_clear_matches_general_lighting_after_layout_changes`.
  `a_rough_metal_loses_no_light` holds the fits to the integrals.
- **What light does on screen is `High`'s**, each part a setting of its own, off unless asked for:
  - **The sky's environment map** (`Settings::environment`, `environment.rs`): the sky with its clouds,
    or the panorama in its place, captured in HDR and prefiltered for every roughness (GGX), a
    layer a frame as the sky drifts, lightning left out and added as it is read. Every surface's specular light reads it; without it they
    reflect the sky's plain colours blended towards its diffuse light.
  - **Reflections of the picture** (`Settings::surface_reflections`, `screen_light.rs`): in every lit
    surface smooth enough, a ray through the prepass's depth, the last frame's picture where it
    lands (blurred by roughness), what stands at the picture's edge where it leaves in front of it,
    and the environment map where it finds nothing. Water keeps its own trace
    (`Settings::reflections`).
  - **Bounced light** (`Settings::bounce`): what the last picture throws onto what is near it,
    gathered at half resolution with how open each place is (the same mask of what is shut), in
    place of occlusion.wgsl's passes.
  - **Soft shadows** (`Settings::soft_shadows`): the sun's shadow edges widen with how far off what
    casts them is.
  - **Fine surfaces** (`Settings::surface_detail`): grain and wear in the normals and roughness of what
    has no maps of its own, and of what has, below the reach of its texels.
- **After the scene**, `High` with float targets: **motion blur** (`Settings::motion_blur`,
  `motion_blur.rs`: a shutter open for a share of a film frame whatever the frame rate, along the
  motion the temporal resolve reads; it needs `Settings::temporal`, and is 0 unless asked for: under
  a camera that follows a runner it smears the whole ground), **local exposure**
  (`Settings::local_exposure`, post.rs: a 40 × 24 × 8 bilateral grid of the scene's luminance, laid out as
  the eye meters it) and the **sun's shafts** (with bloom and `Settings::volumetrics`: the bright sky
  round the sun dragged away from it, at bloom's half-size levels). **Film grain**
  (`Settings::grain`) is every tier's but the Flat path's.
- **Puddles** (`Lighting::puddles`) are the ground's own shading, on every tier: standing water in the
  hollows of what lies level. It is only seen; nothing in the rules knows of it.
- **Still under a moving camera.** Multisampling smooths the edges of geometry and nothing else, so what
  a shader decides per pixel must not turn on a rounding error. A count or a choice (how many boards
  fit a face, which way they run) is made only from flat inputs (`@interpolate(flat)`, the same bits
  in every vertex of the face): a value rebuilt from interpolated ones differs in its last bits from
  pixel to pixel, and where two counts fit alike each pixel picks its own. `dress.wgsl`'s `Face::size`
  states the rule; `a_face_two_counts_fit_alike_holds_still` holds every pattern to it, on boxes and
  buildings. Nor may it turn on which half of something thinner than a pixel the pixel's middle falls on:
  a line is as wide as the pixels it is seen in or fades (`arris`, `line_coverage`;
  `a_face_narrower_than_a_pixel_holds_still`). Shading is sampled at the pixel's middle, never `centroid`:
  measured on a castle's gates, that flickers more, a flat face's triangles no longer meeting
  evenly. Geometry itself thinner than a pixel still breaks into dashes under four samples; only temporal
  anti-aliasing or supersampling (`Settings::temporal`, `render_scale`) steadies it, so it is left to the
  surface to draw ([detail-meshes.md](detail-meshes.md)). Flicker of any cause is measured, not
  looked for: `integra_render::steady` draws a view along a move of one pixel and finds the pixels that
  turn back more than once (`integra scenery --steady` in the game).
- **GPU-driven culling is `High`'s; impostors are every tier's.** Retained placement sets of static meshes are
  culled in compute against every view of the frame, the camera's also against a depth pyramid of
  the frame's own prepass (so nothing is culled by where the camera was a frame ago), and drawn
  with indirect draws; `Fallback`, merged rigid sets and small sets stay on the CPU path
  (`crates/render/src/cull.rs`, its module docs). On the CPU every list is tested against all of
  a frame's views at once, without branches, and stored once, grouped by the views that see it,
  so a shadowed frame copies and uploads an instance once however many views draw it; retained
  sets are kept in Morton order, so a view takes or leaves whole clusters of neighbours
  (`crates/render/src/visibility.rs`, its module docs). A retained set may know its levels of
  detail (`Renderer::upload_lod_instances`, `Lods`: each level's meshes and distance, grown with
  an instance's scale, a reach, per-level caps, a dithered hand-over into the next level, a give-way
  distance): at `High` the cull pass picks each instance's level every frame and writes it into
  that level's run, one indirect draw per level and mesh, remembering each pick for a hysteresis
  band (sets of a few hundred instances or more: a smaller one's few clusters cannot tell a view
  which levels it holds); otherwise the CPU picks again every couple of metres, every set in the
  same frame, with the same rule and band, each level a set of its own. Nothing is sorted again as the camera moves
  (`crates/render/src/static_mesh/lods.rs`, its module docs). Boxes may be retained too
  (`Renderer::upload_boxes`, `Frame::box_sets`, `crates/render/src/box_sets.rs`). They are
  Morton-clustered as a mesh set is; each view takes or leaves whole clusters and draws at most
  `MAX_DIRECT_RANGES` runs of the set's own buffer, joined across their narrowest gaps. Nothing is
  uploaded while a set stands. A town's chunk is one set; a window's screens are written out of it
  while open. An impostor (`Renderer::bake_impostor`,
  `crates/render/src/impostor.rs`) is a set of meshes baked once on the GPU, through their own
  shading, into a hemi-octahedral atlas, and drawn as a static mesh of its own with the props'
  own instances, so it is culled, shadowed and lit like them; a caller hands a prop over to it by
  dissolving the two through complementary dithers (`MeshInstance::dissolved`). The bake is render
  passes only (its atlas's levels too, `crates/render/src/mipmaps.rs`), so `Fallback` bakes and
  draws impostors as well, culled on the CPU. A pixel blends the four frames round the way it is
  seen from, each at the level whose texels are one pixel of the output wide, colour weighted by
  what each texel holds of the prop (the atlas is premultiplied), so a prop a few pixels tall
  neither shimmers nor darkens. Normals are kept as each frame sees them and turned back one frame
  at a time before they are blended, since two octahedral codes either side of the code's fold have
  no mean; what is a leaf is kept with the occlusion and lit as leaves are (`shade_leaves`), the sun
  through them and all; and an impostor is cut where leaves are, so multisampling draws its edges too.
- **Where tiers diverge.** Passes and pipelines branch on the tier the renderer holds. Every shader
  module starts with the tier's constants (`TIER`, `TIER_HIGH`, …; only WGSL directives such as
  `enable f16;` go above them) for small differences in WGSL;
  what only a higher tier may even declare (a `var<storage>`) lives in WGSL files only that tier's
  modules include. Budgets (shadow resolution, cascades) are separate from tiers: WebGL2 in a
  browser gets the lean ones, a native GL at `Fallback` the native ones.
- **A module holds only what its variant uses.** Beyond its tier, each module is assembled for a
  `Variant` (`crates/render/src/tier.rs`): the Flat path, the clouds (off, flat, marched), the sun's
  shadow maps, ambient occlusion, the shelter map, the lens, the effects' detail. A feature off
  leaves its WGSL file out or puts in its stand-in (`shadows_off.wgsl`, `clouds_off.wgsl`, ...: a
  few lines that bind nothing), and the scene's bind group layout leaves out what it would bind.
  Then only the declarations the entry points reach are kept, without comments, so neither naga
  nor a browser parses what the variant cannot run (`examples/wgsl` dumps every variant).
- **Indirect light is baked by the caller, lit by the renderer.** Surfaces carry their own baked
  occlusion and sky visibility (`BuiltVertex::with_light`, `Instance::with_light`), which every
  tier draws. At `High` a caller may also hand the renderer irradiance probes
  (`Renderer::add_probes`, `crates/render/src/indirect.rs`). Probes are lighting-free: each ray
  ends on the sky or on a surfel that keeps its albedo, a mask of the sun directions that reach
  it, its openness to the sky, its static lamp light, the probe in front of it and a fill (a
  share of the sky it shows besides: a caller's lift for an eye adapted to a room's dark). The
  renderer relights them on the CPU when the sun or sky changes, without tracing again (each
  surfel throwing on the light its probe gathers, bounce after bounce), and writes those near
  the camera into a 3D volume that `shade_surface` reads (indirect.wgsl, which every module with
  common.wgsl includes; at `Fallback` a stand-in that declares no bindings). The volume goes round
  in x and z: as the camera moves only the slices it comes to are written, and a sun that moves
  relights the lot a share a frame, the oldest first. Along each edge of its lattice a probe set
  may say where a wall stands (`ProbeSet::walls`): the shader reads such an edge from the
  surface's own side of the wall, so a lit room does not glow through into the street, at a cost
  only where a wall is near. The tracer is the engine's (`integra_render::bake`: solids in a
  four-wide tree of boxes, a heightfield under a pyramid of its greatest heights, panes letting a
  share of light through, rooms showing a share of the sky, exact shapes met through the caller's
  `Surroundings`, rays a Hammersley set about the normal; the same bits on every target). It is run
  by the caller where the geometry is known: the town's on its builders' workers, never on the
  page. The renderer never sees hulls.
- **The map's ground is shaded once at `High`** (`Settings::ground_cache`,
  `crates/render/src/ground_cache.rs`). It is the dearest surface of a frame, up to three layers of
  noise seen along three axes, and nothing in it changes. A caller hands over the grid its chunks are
  meshed from (`Renderer::upload_land`, `draw_land`) and draws them as `MeshInstance::of_land`; a
  compute pass bakes the ground's own shading (`ground_material`, the function the live shader calls)
  into nine square windows round the eye, from 1 cm a texel over 20 m to 2.56 m over 2.6 km, and a
  pixel reads the two about its own size. Texels wrap round, so a moving eye bakes only the strips it
  uncovers, and at most a million texels a frame after a cut. Worked out live as before: whatever is
  finer than the finest texel (the ground at your feet), steep faces, dug and built-up ground (its
  meshes are not of the heightfield), stills, and any window not baked yet. Decals, wetness, snow and
  light go over it either way. About 150 MB. A surface that depends on nothing but where it is belongs
  in such a bake, not in every pixel of every frame.
- **The sun's shadows** are cascades, each the smallest sphere round its slice of the view (Valient
  2008), looked up through a tent five texels wide in nine bilinear comparisons (Castaño 2013,
  shadows.wgsl): it peaks at the point itself wherever between texels that lies, so an edge aslant
  over the map fades evenly rather than in steps (`a_straight_edge_casts_a_smooth_shadow`). The
  volume's shafts look the same map up, never past their cascade's own tile.
- **Shadows keep what stands still.** Shadow maps keep what static casters drew
  (`Settings::shadow_cache`, `crates/render/src/shadow_cache.rs`): a cascade's static layer is
  cached and restored, moving casters drawn over it every frame, bit for bit what drawing all of
  them gives, but that a cascade whose slice begins past `SWAY_SHADOWS` draws what sways as it
  stands (so in the wind a wood's far trees stay in its static layer); hero shadow tiles are kept while their lamp and casters stand still; far cascades
  are held while the view stays in them (`Settings::shadow_stagger`). A cascade drawn for one
  frame alone is cut down to what that frame looks up of it (`shadow::Receivers`). Static mesh vertices are
  packed at upload (`Settings::packed_vertices`, fixed when the renderer is built;
  `crates/render/src/packed.rs`). Each of these switches, and the two above, can be turned off
  from the page's URL (`?shadow_cache=off`, ...: `Settings::with_switches`) to time it.
- **What cannot be left out is depth-tested first.** Dissolving, giving way and handing over discard
  fragments, and a shader that may discard and writes depth is tested only after it has run. Each
  camera draw of which nothing is left out this frame uses a pipeline compiled without the
  discards (`crates/render/src/static_mesh.rs`, *Solid draws*), on every tier.
- **Local lights are clustered at `High`.** A frame hands the renderer any number of lights
  (`Effects::lights`, plain point lights; `Effects::lamps`, `Lamp`s that stay: a cone, a paper
  lantern's shape, a seeded flicker, a hero shadow asked for; `crates/render/src/lights.rs`).
  Callers hand every lamp they have: the renderer's ranking (`importance`, capped by
  `Settings::lights`) is the one cut, and `flicker`/`waver` the one flame curve (a flame's glow
  drawn with the same seed wavers in step with its light). Each fades out over the last part of
  `Settings::lamp_distance` from the camera, so nothing pops. At `High` the most important (`MAX_CLUSTERED`) are binned on the CPU into a grid of
  clusters over the view (`CLUSTERS`: screen tiles, depth slices exponential out to the lamps'
  reach), and every lit surface, the grass, the smoke and the volumetric light read only their
  own cluster's lights from storage buffers (lights_high.wgsl); a few lamps cast hero shadows
  from a small depth atlas (`Settings::hero_shadows`, boxes and meshes casting: only what each
  lamp reaches and what is large enough seen from it, a far lamp at a coarser share of its
  tile). At `Fallback`
  the scene uniform holds the steady few (`FALLBACK_LIGHTS`): chosen with hysteresis and faded
  in and out (lights_fallback.wgsl). The budgets (lights per cluster, listings, the list's
  memory, the binning's work) are the module's tests; what assigning a town's lamps costs the CPU
  is a performance guard against Bevy's and PlayCanvas's clustering (`render.lights*`).
  `Lighting::lamps` says how far into the evening it is: callers light their lamps by it, and
  lamps' and windows' glow follows it.
- **Water over the scene's copy.** At `High` with reflections on (`Settings::reflections`,
  `crates/render/src/water.rs`), the scene pass ends before the water: the opaque scene's light
  is copied, its depth turned into a pyramid of 1 / view depth (compute; unprojected through the
  view's inverse, so it holds whatever convention the depth buffer keeps), and the water is
  drawn once at the reflections' resolution (half or full), each pixel's reflected ray marched
  hierarchically through the pyramid. A second pass continuing the scene's draws a wet band over
  what stands at the waterline, then the water itself (refracting the copy, absorbing and
  scattering with depth by the frame's `Lighting::water`, caustics on the bed, the trace's
  reflections, reconstructed from the texels around each pixel that the water showed through, or
  the atmosphere's sky where it found nothing), then what is drawn over water.
  Water is still only meshes with `Shading::Water` (`mesh::water`, `lake_surface`); without
  reflections, and at `Fallback`, it is blended over the scene as before.
  Waterfalls (`Shading::Fall`) are blended after the water on every tier and path: in that pass
  with reflections on, in the scene pass without.
- **VFX on every tier, their dearest parts scaled.** Effects written as data (`crates/vfx`,
  `integra-vfx`: emitters and their trails, ribbons and arcs, shapes, lights, distortions, fog,
  volumes, each layer with a role a lower quality may thin; [*Effects as data*](effects.md)) become the
  renderer's VFX (`crates/render/src/vfx.rs`): flipbook
  sprites lit six ways by the sun, sky and lamps (water's, a `liquid` book's, by their normals:
  the sky and the sun reflected with a fresnel, tinted by their thickness, foam over them), ribbons and parametric shapes with scrolling,
  eroding materials. Both tiers draw them with one shader (vfx.wgsl, vfx_draw.wgsl; the GLSL ES
  3.00 `integra-webgl` translates takes it as it is, the Flat path's too), in one back-to-front
  order with the particles and the elements' sprites (`soft_order.rs`: at most `MOST_RUNS`
  draws). The light a VFX gives off (a ramp's: `vfx_shown`, vfx.wgsl) is held against a dark
  scene's lifted exposure and the grade's white balance: a night's exposure (stops up) would
  otherwise put a whole fire at the top of the curve, one pale colour from heart to skin. The
  night's grey and blue are the dark-adapted eye's and take only dim light (`Grade::night`,
  `night_dim` in tone.wgsl), and the tone curve keeps vivid light's hue to its top, so a fire by
  night keeps the orange it has by day. What scales:
  - **Distortion** (`Settings::distortion`, `High`; `distortion.rs`): sprites, ribbons and
    shapes whose height bends the scene behind them (heat over fire, a shockwave's front, a
    warp, a portal's ripples). Their slopes, read on either side of each pixel from a blurred
    height so they run smoothly, are summed as pushes into a target of their own (tested against
    the scene's depth in the shader), then laid over a copy of the scene taken after every soft
    sprite and the weather, before the guides. A push fades where it meets what stands behind it
    by the scene's own depth, a pixel at a time (not the half-resolution prepass soft sprites fade
    by, whose 2×2 steps a push would cut into what it bends). Off (and at `Fallback`) they are
    left out.
  - **Half-resolution soft sprites** (`soft_half.rs`): the volumes below always, and with
    `Settings::vfx_resolution` at half the flipbooks' smoke and fire too, drawn into a target of half the scene's size per side, depth-tested against
    the farthest depth of each 2×2 block, and laid back with a depth-aware upsample (a pixel takes
    only the texels near its own depth, else the nearest in depth), so edges against geometry do
    not halo. They are laid over the scene at one place in the shared order, chosen to put the
    fewest sprites the wrong way round: the other kinds' runs before it are drawn behind all of
    them, those after it in front (exact where the kinds do not overlap in depth; a ribbon
    threading through a smoke wall is wholly in front of it or behind it). At `Fallback` only
    without multisampling (WebGL2 reads no multisampled depth).
  - **Fog** (`Vfx::fog`, `FogBlob`; `High` with volumetric light, `air.rs`): balls of smoke,
    dust or glowing mist an effect fills the air with, added to the froxel volume's medium, so
    a boss's smoke screen takes the sun's shafts through the shadow maps, the sky's light and
    the lamps' halos, glows with its own light and hides what is behind it, as the mist does;
    capped and culled each frame, nothing read without any. Fog does not shadow itself.
  - **Emitters expanded on the GPU** (`Settings::vfx_compute`, `High`; `vfx_emit.rs`): a stream of
    flipbook sprites may be handed over as one `VfxEmitter` record (what it spawns, its closed-form
    motion, its curves baked into rows of 32 samples; `integra-vfx` makes them with
    `Output::compact`) rather than a sprite each. At `High` a compute pass works every candidate
    out into a sprite buffer of its own, sorted back to front within its emitter on the GPU, and
    the emitters join the shared order as blocks at their centres (`soft_order::VFX_EMITTED`); the
    fill budget counts each by an estimate and thins it with the other sprites. At `Fallback`, or
    with the switch off, the renderer makes the same sprites on the CPU (`VfxEmitter::expand`,
    the reference a test holds the shader to). Nothing is made until an emitter is handed over.
  - **Volumes** (`Vfx::volumes`, `VfxVolume`; `Settings::vfx_volumes`, `High`; `volume.rs`,
    vfx_volume.wgsl): bodies of gas marched through per pixel, where a flipbook is a picture of
    one: a burst's heart, a breath of fire, an orb, lit smoke, seen rightly from every side and
    from inside. Each is its box's far faces (one fragment a pixel, whether the eye is outside it
    or in it); the ray's span is its shape's bound (a ball, a column with a taper, a ring) cut at
    the scene's depth, which the pass only tests and the shader reads, so it meets the ground and
    walls without an edge and what stands wholly before it hides it sample by sample (the
    fragment writes the depth it is entered at). Its density is how deep a point lies under the
    shape's skin less a billow's height of noise (one tiling 64³ RGBA8 texture of gradient and
    cell noise, made on the CPU on the first frame volumes are on: wisps, billows, finer billows,
    variation), so it has a surface of billows rather than a pattern on a ball; wisps break its
    body into filaments. It is lit by the sun (the scene's shadow taken once at its centre, then
    its own along a short march towards the sun, forward scattering, further bounces
    approximated so creases do not go black), the sky above and below, the lamps round it and its
    own fire from inside; where it is hot it gives off its ramp's light, the billows' heads
    cooling before the creases between them, a body part cooled no hotter than its ramp's bright orange (its
    white is a flash's and a core's). `VfxVolume::form` shapes what a ball of billows cannot be: a
    column cooling and breaking up the way its gas travels (a jet at the mouth, tongues, then
    dark smoke), a ragged surface and sharp filaments, a core at its hottest whatever is round
    it (an orb: black smoke, so no sun on it, with a core, filaments about its swirl and a
    hollow's crisp rim). Where a ray enters a body thick enough to show a surface it finds where the body
    begins and steps on from there, so thick smoke shows neither the grain of dithered steps nor
    their bands; nothing is carried over between frames. A kind of the shared order by their
    centres (`soft_order::VFX_VOLUMES`), always marched at half resolution (a quarter of the
    pixels; gas has no edge a half-resolution texel blurs, and the upsample is depth-aware), the
    half-resolution depth and its composite cut to the pixels the volumes cover where only they
    are drawn there. At most `MAX_VOLUMES` a frame (the nearest), steps by the setting
    (`VolumeDetail::steps`: 32 lean, 56 full), and past a frame's budget of pixels times steps
    (`VolumeDetail::budget`) every volume marches with fewer, down to `LEAST_VOLUME_STEPS` of
    them, so a fight full of fire skills costs the budget, not a multiple of one burst (an RTX 3080
    Laptop GPU: about 0.27 ms for one near burst at 1080p `high`, at most about 1.7 ms however
    many; `max` at 1440p at most about 2.3 ms). Each ray takes the sun's march afresh once a
    whole step from the last, not at every quarter step under a surface. `VfxVolume::screens` is
    what one covers, for a caller's budget.
    Off (and at `Fallback`): no pipeline, no noise, left out of the frame. **They shadow the
    scene** from the key light (`volume::casters`, `volumes_shadow` in common.wgsl, inside
    `sun_shadow` and `air_shadow`): the nearest `MAX_CASTERS` balls and columns (rings cast none)
    are handed over in the scene's uniform as their world-to-own-space rows, and every shaded
    point integrates each one's smooth density (1 - r² across its shape, a share of its
    extinction for the billows its march has and this has not) along the way to the light in
    closed form: no march, no texture, no extra pass, a few dozen operations a caster for each
    lit pixel, soft at its edges. A volume is lit past every shadow but the volumes'
    (`air_shadow_bare`): it shadows itself by its own march.
  Shinobi Society's graphics presets (a file of its page, mapped onto these settings by its
  client) turn distortion on at high and max, draw the flipbooks at half resolution at low and
  medium, and march volumes (at half resolution) at high (lean) and max (full) only.
- **Native in mind.** The native client (`Ultra`) is not built yet, but nothing may close the door
  on it: the renderer takes any `wgpu::SurfaceTarget` (a canvas today, a winit window later),
  knows nothing of the browser, and a native-only technique goes behind
  `cfg(not(target_arch = "wasm32"))` as well as the tier, so the browser build never carries it.
  Browser-only plumbing (canvas, input, WebSocket, the frame loop) stays in the game's browser client
  and `crates/web`.
- **WebGL2 is the engine's own backend.** Where the browser has no WebGPU adapter, the renderer
  runs on `crates/webgl` (`integra-webgl`): a wgpu custom backend written straight over WebGL2, so
  the renderer stays wgpu code while a frame costs little more than the GL calls it needs (no
  wgpu-core tracking or validation, no recorded-then-replayed command buffers with a GL state reset
  each: commands go through a state cache, vertex arrays and framebuffers are made once and kept,
  uploads go straight to GL, as three.js's WebGL renderer does, but for large texture writes:
  their bytes are copied into a reused pixel buffer and the textures filled from it at the next
  submit, which keeps Chrome's slow texture path off the caller). It keeps wgpu's GL conventions so it draws the same pixels; natively
  `INTEGRA_BACKEND=webgl` puts headless renderers (and so the renderer's tests) on it over a
  borrowed GL context. wgpu's own WebGL backend is not built. For weak devices it keeps shader
  work small: programs are keyed by their GLSL and binding slots (shared by identical pipelines,
  reused by a rebuild, deleted with their last pipeline), each stage is translated once while a
  program uses it, and with `KHR_parallel_shader_compile` programs compile while the renderer's
  startup yields to the browser and are checked at first use. It uploads block-compressed
  textures (BC7 through `EXT_texture_compression_bptc` with the rest of the BC family, ASTC
  through `WEBGL_compressed_texture_astc`) and reports their features only where the context
  has them. A WebGPU-only call reaching it is a validation error, not a crash.
- **Headless renderers pick their adapter by policy** (`crates/render/src/adapter.rs`, a pure
  function over the adapters' infos, unit-tested without a GPU). Where `/dev/dxg` exists (WSL,
  whose GPU is the Windows host's: a hang there freezes the host) only a CPU adapter may be opened
  by default (lavapipe over Vulkan, llvmpipe over GL): the Vulkan loader and Mesa are pointed at
  them unless the environment already chose, and any other adapter is refused, with the adapters
  seen, before a device is requested; `INTEGRA_BACKEND=webgl` goes through the same choice.
  `INTEGRA_GPU=host` opens the GPU instead, and `scripts/render.sh` is how tools get it: under the
  sandbox's `gpu-run` (a wall limit, one render at a time in the queue's `gpu-render` class, never
  while GPU work is paused after a reset), with Vulkan pointed at Mesa's Dozen alone (Vulkan over
  Direct3D 12, installed by the sandbox image at `/opt/dozen`, outside the loader's search path).
  Dozen is not Vulkan-conformant, which wgpu hides unless asked
  (`AdapterPolicy::instance_flags`), and it caps index values at 2^24 - 1, which `High` does not
  rely on, so it draws at `High`: a terrain view matches lavapipe's at 51.6 dB PSNR in a third of
  the memory. Where any of that is missing `render.sh` falls back to `scripts/soft.sh`, which
  also drops the `LD_LIBRARY_PATH` that puts the host's GPU libraries in reach (a process cannot
  clean that for itself); tests whose pictures are compared against lavapipe's run there. The
  WGSL check (`scripts/check-wgsl.mjs`) launches no browser on WSL, as one there may not take the
  GPU: under `soft.sh`, with `--dawn DIR`, it asks the same compiler through Dawn's binding for Node
  (the npm package `webgpu`, installed outside the repository). Elsewhere the strongest adapter wins:
  discrete, integrated, other, CPU, with `INTEGRA_ADAPTER` naming a preferred one first; between
  equals a backend that reaches `High` goes before GL.
- **Quality is a setting, capability is a tier.** What a renderer draws within its tier is its
  `Settings`, given when it is built (`Renderer::new(gpu, settings)`, on a `Gpu` opened first so a
  client can choose them from the adapter before anything compiles) and clamped to what the
  adapter can do. Every optional feature switched off costs nothing: its pipelines are not built
  (and a shader module only it uses is not compiled), its targets not allocated (the scene's
  bindings name a texel-sized stand-in that nothing samples), its passes not encoded
  (`Renderer::footprint` counts what is held, the shader bytes and bindings too, and a test checks
  the all-off renderer against it).
  `Renderer::new` and `Renderer::headless` prepare recipes for the selected passes. A first
  draw, dispatch or bundle recording creates each pipeline it binds, including its shader
  modules. Later draws share it. The first use of a new material or effect can therefore stall.
  When only a few materials are known ahead of time, call
  `renderer.prewarm_mesh_shadings(&[Shading::Bark, Shading::Foliage]).await` after installing
  the desired settings. This prepares the installed mesh passes for those materials, including
  their merged and depth variants where applicable. It skips pipelines already in the cache.
  Chromium compiles the selected descriptors asynchronously before the live cache takes the
  results. Sky, post-processing, culling and effects remain separate. The first foliage upload
  or warm-up also submits the leaf texture bake. A replacement device repeats the bake if the
  original renderer had prepared it.
  `Renderer::new_prewarmed` pays for the configured passes during loading. The game's
  `Renderer::new_preview` warms character rendering first and stages the world in two builds.
  Both warm the separate helpers, including culling, skinning, mipmaps and UI, and use
  Chromium's asynchronous compilation path for the main render and VFX compute pipelines.
  `footprint()` counts realized render pipelines in the main and shadow caches and assembled
  modules. It excludes pending recipes and separately managed helpers. See the
  [startup measurements and trade-offs](../../bench/optimizations/frame-startup.md).

  A `Want` describes multisampling, the world's passes and each feature. Builds reuse matching
  recipes and compiled pipelines by key, including the shader source and variant. A newly
  enabled feature becomes available when its build is installed. One `Want` follows the scene
  rather than a setting:
  layered scans (`Shading::Layered`, `Renderer::upload_layered_mesh`: a scan's maps with an
  overlay at UVs of its own) have a group layout, entry points and pipelines of their own, built
  with the first layered mesh (the renderer runs that build itself, with background compilation
  in a prewarmed browser renderer) and with the world's passes from then on, so the
  single-layer textured scans bind, interpolate and compile exactly what they did and a world
  without one builds none. Their fragment stage sees 16 sampled textures at `High` with every
  feature on (WebGPU's default per-stage limit; a textured one 13): a texture more in the scene's
  group would need one of the overlay's bound elsewhere. Occlusion culling and the irradiance probes have
  settings of their own, apart from ambient occlusion: culling draws the prepass for itself when
  nothing else does.
- **The Flat path** (`Settings::flat`, the weakest devices' quality, not a tier) compiles every
  scene module as its `FLAT` variant (a constant in the module's prelude, `tier.rs`, so what it
  leaves out is not in the program): the scene graded and tone-mapped as it is drawn
  (`encode_hdr`, the same tone mapping and look as the composite's, `tone.wgsl` and `look.wgsl`:
  AgX, or a plain clip under `Settings::tone_mapping`'s `Linear` for fixed-exposure references) into an
  8-bit sRGB target, the output itself where the output is sRGB or has an sRGB view (a WebGPU
  canvas is configured with one; unverified on a real swap chain), with no composite unless a screen
  effect is on or the scene is drawn at another size; the sun, the sky's diffuse light, baked
  occlusion and the few local lights; each dressing reduced to its identifying construction at
  its cheapest (`dress_flat` in dress.wgsl: the stones, boards, tiles and courses laid out as the
  full dressing lays them, each piece its own tone, the joints drawn; no fine octaves, wear or
  relief); no weathering; and none of what needs a float target. Block-compressed model textures
  (BC7 with BC5 for the normals, ASTC) are used at every tier, wherever the adapter decodes them.
- **Feedback is the same on every tier.** What a game lays over the picture to make things felt
  (speed, time slowed, blows landing and being struck from one side, a model's hit flash, the
  camera's roll) is drawn by the scene and composite passes both tiers share, from uniform blocks
  alone; a frame that asks for none of the screen effects takes the smaller composite. So is a
  model fading in (`ModelInstance::dissolve`): its share left out pixel by pixel through the
  ordered dither static meshes dissolve through, in every pass it is drawn in (its shadow, depth
  and hair too).
- **Losing the GPU.** WebGL2 reports it as a lost context (the page waits for the browser to give
  it back), WebGPU as a lost device (`RenderError::DeviceLost`: the shell builds a new renderer on
  the same canvas at once). Either way the new renderer takes over from the lost one
  (`Renderer::take_over`, `keep.rs`): it keeps what it was given (models uploaded whole, meshes and
  buildings as they went to the GPU, placement and box sets, blades, decals, probes, weatherings,
  the VFX library's books) and makes each again on the new device under the same id, impostors
  baked again a few a frame. Texture data decoded from files the caller can have again is not
  kept (`upload_prepared` models, surface maps and the textured meshes sampling them, VFX layers),
  nor a mesh its caller makes again from what it keeps and says so (`Renderer::release_source`):
  those ids are lost, and their caller uploads them again when `Renderer::restores` changes.
