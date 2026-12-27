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

## Where each file of the Rust is

| Rust | here |
|---|---|
| `lib` `frame` `prepare` `encode` | `whole/{renderer,view,picture,prepare,encode,present}`; the frame's data `data/frame` |
| `keep` `inset` `memory` (the sum) | `whole/{keep,inset,footprint}`, `effects/inset` (an inset's own overlays) |
| `settings` `lighting` `motion` `bursts` `fill`, the data of `volume` `vfx*` `shatter` `tags` | `data/*` |
| `packed` `sort` `frustum` `view_cone` `math*` | `math/*`; the matrix is `ig.math.Mat4` (`../math/matrix.blood`) |
| `tier` | `shaders/{tier,library,sources}` |
| `pipelines*` `startup` | `pipelines/*`; `Core.change`, `advance` and `Pipelines.step` compile beside the frames |
| `gpu` `uploads` `shared` `bound` `baked` `targets` `textures` `mipmaps` `timing` `memory` `readback` `glance` `snap` `soft_order` `weathering` | `base/*` |
| `adapter` | `adapter.blood` (which GPU a program opens, for a window and without one) |
| `static_mesh*` `cull` `visibility` `indirect` `mesh` `leaf_cards` `impostor` `scenery` `placements` | `meshes/{static_mesh,retained,merged,chunks,lods,mesh_prepare,mesh_draw,gpu_cull,visibility,view_cull,impostor,scenery,surfaces,placements,weld,leaving}` |
| `models` `skinning` `strands` `hair` | `meshes/{models,model_maps,model_source,skinning}` |
| `box_sets` `blades` | `meshes/{box_sets,shape_lists,blade_fields}` |
| `lights` `shadow` `shadow_cache` | `light/{lights,clusters,local,steady,heroes,cascades,shadows,shadow_cache,receivers}` |
| `air` `atmosphere` `clouds` `storm` `weather` `water` `ground_cache` `panorama` | `light/*` of those names; `ground`; the wind they all drift on `base/wind` |
| `balance`, what of `feedback` a game gives (`Hit`, `Accent`) | `data/balance`; what a frame makes of it `light/balance` |
| `post` `temporal` | `light/{lens,temporal}` |
| `environment` `screen_light` `motion_blur` | `light/*` of those names |
| `indirect` (probes) | `light/probes` |
| `vfx*` `particles` `effects` `volume*` `soft_half` `distortion` | `effects/{overlays,vfx_draw,vfx_library,vfx_slots,vfx_emit_gpu,vfx_sim_gpu,volumes,volume_noise,soft_targets}` |
| `vfx_mesh` | `effects/pieces`, uploaded by `whole/debris` |
| `vfx_body` | `effects/body` |
| `decals` `shatter*` `guides` `tags` `ui` `layers` `bake` | `effects/{decals,drape,surfaces,shatter,shatter_gpu,guide_mesh,guides,tags,interface,bake}` |
| `guides/strokes` `guides/marks` | `effects/{strokes,marks}`; what a game says of a guide `data/guides` |
| `trails*` | `data/trails`; `effects/trails` (a frame's cross sections, on the CPU), `effects/trails_drawn` |
| `regression*` `feedback` `vfx_render` `crowd` (tests) | `whole/*_tests`, `golden/scenes`; the parts' own `*_tests` |
| `steady` | `whole/steadiness` (what flicker is measured by: `sweep`, `Steadiness`) |
| `examples/wgsl`, `benches` | `main.blood`, `bench.blood`, `base/upload_bench`, `meshes/{mesh_bench,gpu_bench}`, `light/bench` |

Left out on purpose: the sort's path for keys that repeat often (no list the renderer sorts has them), the names of
builder functions (`with_…`: a literal says it), what only `wgpu` needed (`create_buffer_init`, layouts as values).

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

`golden/scenes/<name>.scene` is a scene recorded from the Rust: every call that gave its renderer something, and every
frame. `<name>.bin` is what the Rust's last picture was at High, Fallback and Flat. `whole/scenes_tests` plays them.

- `scripts/record-scenes.sh <copy of integra>` turns a copy of the Rust into one that records: its tests, or a game built
  against it, write their scenes to `$INTEGRA_SCENE`.
- `scripts/oracle.sh render whole <scene> high|vertex|unpacked|fallback|flat <out>` draws one with the Rust, `blood run render --
  whole ..` with this; `whole-compare` measures and lays them side by side, `whole-golden` writes the `.bin`,
  `whole-trim` keeps the last frames, `whole-cost` times prepare, encode and submit in either: `crowd` is there
  for that, the frame the Rust times itself (`crowd.rs`).
- `scripts/gpu-web/build.sh` makes `scene.html`, which plays one in a browser beside the Rust's picture.

## Working in it

- One package, one namespace: test names and `priv fn` helpers, those in tests too, are unique across it: put your
  part in the name. `test_core(options)`, `close_core(core)`, `plain_settings()` (`base/triangle_tests.blood`) open
  and close the software renderer; `gpu-run --cpu -- blood test render/light/x_tests.blood`.
- Shaders are the Rust's (`shaders/shaders.c` embeds them by relative path). A new pipeline is a `Pipe` with its recipe
  (`pipelines/recipes.blood`) and its groups (`groups.blood`); `library_tests` holds every bind group to the WGSL.
- Golden values: add `oracle/render/src/probe/<part>.rs`, a module of the whole Rust renderer, so it sees private
  things; `lcg.blood` draws the same inputs. `oracle-render bench` and `blood run render --release -- bench` time both;
  `mesh-bench`, `upload-bench` and `mesh-gpu-bench` (what only a real GPU tells) are the others.
- An upload ring is not needed: `ig.gpu` stages writes itself, in the order they are made.
- Build releases with `--lto thin`: it takes 5 to 15 % off packing, lights and emitters and a quarter off fitting
  particles; sorting and culling cost the same without.
