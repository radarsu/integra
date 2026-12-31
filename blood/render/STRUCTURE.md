# How `ig.render` is put together

A frame is plain data (`Frame`, `data/`); `Renderer.draw(frame)` turns it into passes. The renderer is a
struct of parts, each owning its GPU objects and knowing only what lies above it:

```
Renderer { core: Core, uniforms: Uniforms, targets: Targets, profiler: Profiler,      base/
           weatherings, baked, shapes, looks                                          base/
           meshes: Meshes      static meshes, culling, models, boxes, blades          meshes/
           light: Light        lights, shadows, air, clouds, water, ground, lens      light/
           overlays: Overlays  soft sprites, vfx, decals, shatter, guides, tags, ui   effects/
           group (the scene's), output, plan, kept, .. }                             whole/
```

`Core` is the device with its adapter's `caps`, the `settings` and `switches` in force, the pipelines and their
layouts, the shared samplers and stand-in textures, and the count of bytes sent. Everything that writes to the GPU
takes `mut core`.

## What a part offers

| | |
|---|---|
| `X.new(mut core, ..) -> X` | what lives as long as the renderer: buffers, tables, fixed groups |
| `x.resize(mut core, targets)` | its own sub-targets after `Targets.remake` or a `Change` of settings |
| `x.prepare(mut core, frame, seen, mut uniforms ..)` | CPU work and uploads; fills *its own* fields of `SceneUniform`, `PostUniform`; returns whether `scene` must be made anew |
| `x.bind(mut entries)` | its bindings of the scene group (below), as `Uniforms.bind` and `Baked.bind` do |
| `x.encode..(mut core, mut encoder, mut profiler, ..)` | a pass of its own; or `x.draw..(mut core, mut pass, mut bound, ..)` in one that is open |
| `x.walk(mut walk, gpu)` | its GPU memory; what it made is in a `Held`, which walks and frees it |

Methods take themselves, `mut core`, then `uniforms`, `targets`, then the frame. Settings: `core.change(settings,
switches)` says what to remake (`Change`); `core.advance()` once a frame installs what was compiled meanwhile.
`core.pipe(.MeshMain)` is none where the settings have no such pass, and compiles it if it is not there yet: draw nothing
without one, and ask *before* a pass is opened (a pass is linear and must be ended). Draw through one `Bound` a pass: it drops what is set already.

Types come from where they are made: poses are `ig.model.Rigid` (`Bone.of` packs one), cloth `ig.model.Vertex`, the
interface `[ig.ui.Quad]` (`Frame.ui`). Its atlas is not in the frame: `r.overlays.interface.show(mut r.core, atlas)`
uploads what changed since the revision it holds.

**Allocation.** Scratch lives in the part (`Vec.clear`, not a new one); `UniformBuffer` writes what changed,
`InstanceBuffer.upload` packs in place, `DepthOrder` sorts warm without allocating. Every part's test asserts
`std.perf.heap_allocs()` stands still over a second frame.

Below, 2 is `meshes/`, 3 `light/`, 4 `effects/` and 5 `whole/`.

**The scene group** (group 0 of every scene pipeline; `core.scene_group` drops what the variant lacks and stands in
for what is missing):

| binding | who | | binding | who | |
|---|---|---|---|---|---|
| 0, 1 | `Uniforms` | view, scene | 8 | 4 | decals' block |
| 2, 3 | 3 | cascades' atlas, its sampler | 9–13 | 3 | air: sampler, transmittance with the environment map's layers, sky, aerial, volume |
| 4 | 5 | `targets.ao_view`: the occlusion, or the light on screen's layers | 14–16 | 3 | probes: block, sampler, light |
| 5 | 3 | burns | 17, 18 | `Baked` | noise, its sampler |
| 6 | 3 | shelter | 19–22 | 3 | lights: grid, list, clusters, hero shadows |
| 7 | 5 | `weatherings.buffer` | | | |

View slots of `uniforms.views` (`view_offset`): 0 the camera, 1–4 cascades, 5 shelter, 6–9 heroes, 10 half resolution.

## The passes, in order

Compute: instances culled for every view but the camera's (2) · models skinned (2), into as many buffers as one storage
binding makes necessary, each model whole in one and each draw binding its own · ground baked (3) · emitters expanded,
particles stepped (4).
1. shadow cache, shadows, shelter, hero shadows (3, drawing 2's lists) · air tables, the environment map and
   volumetric light (3)
2. prepass, pyramid, cull again, prepass retry (2) · ssao, ao blur (5), or occlusion and bounced light gathered from
   the last picture (3) · clouds at half resolution (3)
3. **scene** (5 opens it): depth first (2) · boxes, spheres, opaque meshes (2) · shattered (4) · models, hair,
   strands, outlines, blades (2) · sky (3) · patches (4) · then what follows if nothing below parts it
4. water depth, reflections, **water** (3), glass boxes (2)
5. soft half, its depth and composite (4) · **soft after**: soft sprites in `SoftOrder`'s runs (4), falling
   weather (3) · distortion (4) ·
   guides (4)
6. tags (4) · temporal resolve, the picture kept for the next frame's light, motion blur, shafts, bloom, meter,
   focus (3)
7. composite, upscale, sharpen (5) · interface (4) · glance, snap, readback (base)

## The whole renderer

`Renderer` (`whole/renderer.blood`) is a struct whose parts are public: what is given to it goes to the part that
keeps it, `r.meshes.statics.upload(mut r.core, ..)`, `r.meshes.models.upload(..)`, `r.light.probes.add(..)`,
`r.overlays.decals.add(..)`, `r.light.ground.upload(..)`. A frame: `prepare` decides everything (views, what is kept,
the plan of passes: `FramePlan`) and uploads, `encode` writes the passes down in the order above and decides nothing.

- **A scene that is not drawn again.** Where a frame is the last one but for what the composite lays over it, the scene
  is kept (`KeptScene`). That is decided before the shadows are planned, or a shadow map would count as drawn that was
  not, and never while the clouds are only half refreshed or what bounces on screen has not settled.
- **Pictures read back** fail (`RenderFault`) where the device is lost or the driver refuses them: no black picture
  stands in for one. A still is counted and timed, but neither shown, glanced at nor snapped.
- **Asking and compiling.** `core.has(pipe)` says whether the settings have a pass; `core.pipe(pipe)` compiles it if it
  is not there yet. Fetch where something is drawn, never to find out.
- **Settings changed while running**: `change_settings` compiles beside the frames, `Pipelines.at_once` pipelines at a
  time, and is installed at the start of a later one (`hold` puts that off); `set_settings` does it at once. A world is loaded in steps after a preview:
  `RendererOptions.world: false`, then `prepare_world`.

### Golden scenes

`golden/scenes/<name>.scene` is a recorded scene: every call that gave a renderer something, and every frame.
`<name>.bin` is what its last picture is at High, Fallback and Flat. `whole/scenes_tests` plays them.

- `blood run render/tool -- whole <scene> high|fallback|flat <out>` draws one; `whole-cost` times prepare, encode and submit:
  `crowd` is there for that (`crowd.blood`).
- `scripts/gpu-web/build.sh` makes `scene.html`, which plays one in a browser beside its golden picture.

## Working in it

- One package, one namespace: test names and `priv fn` helpers, those in tests too, are unique across it: put your
  part in the name. `test_core(options)`, `close_core(core)`, `plain_settings()` (`base/triangle_tests.blood`) open
  and close the software renderer; `gpu-run --cpu -- blood test render/light/<file>_tests.blood`.
- Shaders are WGSL in `shaders/wgsl`, which `shaders/shaders.c` embeds. A new pipeline is a `Pipe` with its recipe
  (`pipelines/recipes.blood`) and its groups (`groups.blood`); `library_tests` holds every bind group to the WGSL.
- Golden values are drawn from the inputs of `lcg.blood`. `blood run render/tool --release -- bench` times the parts;
  `mesh-bench`, `upload-bench` and `mesh-gpu-bench` (what only a real GPU tells) are the others.
- An upload ring is not needed: `ig.gpu` stages writes itself, in the order they are made.
- Build releases with `--lto thin`: it takes 5 to 15 % off packing, lights and emitters and a quarter off fitting
  particles; sorting and culling cost the same without.
