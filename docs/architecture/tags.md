# Tags and picture layers

What a frame shows as data: which tagged model or guide each pixel shows (the tags image), and the
world and the UI apart (the picture's layers), for headless replays and captures.

A picture says what is on screen only to someone looking at it. A replay or a motion capture that
must report it (is the target in view, how much of it, where; is the aiming guide drawn, or hidden
behind a wall) asks the renderer instead. Two settings, both off by default and both tooling, never
a player's: `Settings.tags` (the tags image, `blood/render/effects/tags.blood`) and `Settings.layers`
(the picture's layers, `blood/render/effects/interface.blood`).

- **Who tags what.** The caller, with numbers of its own: `Frame.tags` holds one `u32` per
  `Frame.models` entry and one per guide vertex (`Tags.NONE`, or an empty slice, for none; a
  missing entry is 0, untagged). What a number means is the caller's, as everything else a frame
  holds is: the renderer knows no entity, only which pixels show which number. A guide's
  vertices all take its tag (a triangle takes its first vertex's).
- **What the tags image holds.** One image the scene's size (`Renderer.render_size`), read back
  with `Renderer.read_tags` as a `TagImage` (row-major, top row first), two layers:
  - *stands* (R): the tagged model whose surface is the nearest the scene drew at that pixel. The
    occlusion is the real one: a wall, the ground, an untagged box or another model in front hides
    it, and of two overlapping models each pixel goes to the nearer, whichever is drawn first.
    Models are drawn with their real vertex path (skinned in the compute pass or in the vertex
    shader, cloth posed by its simulation or skinned), cut and dissolved as their prepass is
    (`cut_out`), and their hair cards cut as theirs are. Strands and ink outlines are not drawn:
    where a strand is the nearest surface, no model's tag shows.
  - *over* (G): the tagged guide drawn over the scene there, where `guide_main` draws it (its own
    placement, `vs_guide`'s, nearer than or level with the scene) and its look covers at least one
    8-bit level; of overlapping guides the one drawn last. What is drawn faint and hatched behind
    the scene does not count.
  `TagImage.coverage` sums it up: per layer and tag, the pixels, the box round them and their
  centroid.
- **How it is drawn.** One pass after the scene's last (after the water, the half-resolution
  sprites and the distortions, before the lens and the composite), into an `Rg32Uint` target
  cleared to 0, drawing only the tagged models the camera sees and the tagged guides. It has no
  depth buffer: each fragment reads the scene's depth at its pixel (with multisampling, the
  nearest of the pixel's samples; else the pixel's own) and is kept where it is as near as that,
  within a tolerance.
- **The tolerance.** Depth is reversed float (nearer is larger). A fragment counts where its depth
  is at least the scene's less `fwidth` of its own depth (how much it changes from one pixel to
  the next) less a share of its depth (`TAG_SLACK` in tags.wgsl, 2⁻¹⁶, about 1.5·10⁻⁵ of its
  distance: 0.15 mm at 10 m). The first covers what a sample off the pixel's centre may differ
  by on the model's own surface (at most about 0.4 of a pixel's change for 4× MSAA's sample
  positions, so a model keeps its own pixels with room to spare, at grazing angles too); the
  second, the float's rounding where the surface faces the eye. Anything a centimetre in front of
  a surface facing the eye hides it. Where a nearer surface covers some of a pixel's samples but
  not its centre, the pixel goes to neither: at the edge where one tagged model crosses another, a
  few pixels are untagged rather than given to the one behind.
- **The picture's layers.** With `Settings.layers` on, an image renderer's `Renderer.draw` (what
  headless clients draw with, through `render`) copies the picture into a kept world layer just
  before the UI goes on, and draws the UI a second time into a kept UI layer cleared to
  transparent. `Renderer.read_world` reads the world (RGBA8, sRGB); `Renderer.read_interface` the UI
  alone (RGBA8, its colour premultiplied by its alpha and sRGB-encoded as the image is, since the
  UI blends premultiplied). Laid over the world in linear light (`ui + world · (1 - alpha)`) the UI
  gives the full picture back within a few levels of 8-bit rounding. Stills (`render_image`) keep
  no layers; on a surface the setting is ignored.
- **When to read.** Both read what the last frame drawn left: `read_tags` the last `draw` or
  `render` (or a still's last sample), `read_world` and `read_ui` the last `draw`. A renderer that
  holds neither answers `RenderFault.Off` naming the setting; `read_world` on a surface,
  `RenderFault.WrongTarget`.
- **`High` only.** `Settings.tags` is clamped off below `High`, and tags.wgsl is a `High` file in
  `High` modules only (the tags module and its multisampled twin): WebGL2 never compiles it. The
  layers need nothing of a tier.
- **Off costs nothing.** Off, neither has a module, pipeline, target, buffer or pass, the scene's
  depth is let go after its passes as before, and the draw uniform's tag word is never read
  (`Renderer.footprint`, and the all-off test with both switches in its lists). Insets never
  draw either.
- **What they cost on.** The tags module (the model module's files with guides.wgsl and
  tags.wgsl, about 80 KB of WGSL), three pipelines (models, hair cards, guides), the target (8
  bytes a pixel), a guide tag buffer while a frame tags a guide, the scene's depth stored to the
  end of its passes, and one pass over what is tagged and in view; the layers, two textures at
  the output's size (4 bytes a pixel each), a copy and a second UI pass. On the CPU renderer
  (lavapipe, `Settings.default` at 960×540, six tagged models, a tagged guide disc and twenty UI
  quads) a frame took about 96.7 ms with both on against 94.4 ms off; reading the tags image back
  about 7 ms, both layers about 1 ms.
